# 오프라인 JSON 서버 단위

이 크레이트는 차트 보조기 전체 앱이나 차트 화면이 아니다. 원본의 `run.py:create_server(port, False)` 중 별도로 검증할 수 있는 JSON 경로와 `scripts/chart_control.py`의 인메모리 메일함을 Rust로 구현한다. 개인 설정·로그·DB를 읽거나 외부 프로세스·서버·공급처를 호출하지 않는다. 기본값은 정적 파일 미제공이며, `with_static_root`로 명시한 폴더의 파일만 추가로 제공할 수 있다.

## 연결

Cargo 패키지명은 `chart-offline-server`, 라이브러리는 `chart_offline_server`다. 버전은 상위 앱이 전달한다. 이 단위가 프로젝트의 패키지 파일을 다시 읽지 않는다.

```rust
use chart_offline_server::OfflineServer;
use std::net::TcpListener;
use std::sync::{Arc, atomic::AtomicBool};

let server = Arc::new(OfflineServer::new("0.6.3"));
let listener = TcpListener::bind("127.0.0.1:0")?;
let stop = Arc::new(AtomicBool::new(false));
// 상위 앱이 수명과 스레드를 소유한다. 이 호출은 정지 요청까지 대기한다.
server.serve(listener, stop)?;
# Ok::<(), std::io::Error>(())
```

`OfflineServer::handle(Request, server_port) -> Response`는 소켓 없는 접목 경계다. `Request.peer_ip`와 중복을 보존한 헤더 목록은 신뢰할 수 있는 상위 HTTP 수신부가 채워야 한다. 잘못된 메서드·정적 경로의 최종 응답도 이 함수가 반환한다. API와 컨트롤 라우트가 정적 분기보다 우선한다. 원본의 NUL 경로 예외처럼 응답 없이 닫아야 하는 경우 `Response.status == 0`이며 `to_bytes()`는 빈 바이트를 돌려준다.

`with_runtime(version, Arc<dyn Runtime>)`의 시계와 명령 식별자 주입으로 합성 시각·식별자의 원시 응답을 검산한다. 실제 식별자는 운영체제 난수 16바이트에 UUID v4 비트를 적용한 32자리 소문자 16진수다. `with_server_header(...)`로 원본 기록 환경의 버전 문자열을 명시할 수 있다. 기본 문자열의 `Python/3.14.0`은 HTTP 호환 문자열일 뿐 Python 실행 의존성이 아니다.

검산용 작은 실행기는 `--port 0 --version 0.6.3`으로 시작한다. 바인딩은 `127.0.0.1`로 고정하며 실제 동적 포트를 출력한다. 이 입구를 전체 앱으로 사용하지 않는다.

## 구현 경로와 경계

- `GET /api/package`: 공백과 키 삽입 순서가 있는 UTF-8 JSON. `application/json; charset=utf-8`.
- 다른 `GET /api/*`: 정확히 `{"error":"offline mode","kind":"offline"}`, 503, `application/json`.
- `GET /api/control/tabs`, `GET /api/control/result?id=...` 및 `POST /api/control/poll`, `command`, `result`: 명령 실제 수신·단일 전달·실제 결과 확인을 분리한다. 모든 제어 응답은 `Cache-Control: no-store`.
- `/api/control`은 제어 경로가 아니다. `/api/control/`는 제어 인증 후 알 수 없는 경로로 404다. 마지막 경로의 세미콜론 매개변수는 원본 `urlparse`처럼 제어 경로 판정에서 분리한다.
- `HEAD`는 JSON 핸들러를 타지 않으며 미제공 정적 파일의 HTML 404 헤더만 반환한다. 비제어 `POST`는 HTML 404, `PUT`·`PATCH`·`DELETE`·`OPTIONS` 등은 HTML 501이다. 원본에도 상속 경로에서 제어 405는 도달하지 않는다.
- 연결·리스너 루프백 확인, Host 하나만 허용, 같은 포트의 `127.0.0.1`/`localhost`, Origin·Referer·`Sec-Fetch-Site` 검사를 먼저 한다. 그 뒤 `X-Chart-Control: 1`이 필요하다. 전역 거절은 HTML, 제어 헤더 거절은 JSON이다. CORS를 열지 않는다.
- 명령 64 KiB, 폴링·결과 스냅샷 2 MiB. 탭 32개, 보관 명령 512개. 등록·명령 순서 유지, 탭 15초 미만 활성·120초 미만 보관, 명령 600초 미만 보관, 생성 후 45초를 **초과**해야 만료한다. 명령 만료는 조회·변경 시 정리하며 별도 타이머가 없다.
- 단일 인스턴스의 메일함은 뮤텍스로 보호한다. 원본 모듈 전역 저장소와 달리 서로 다른 `OfflineServer`는 상태를 공유하지 않는다. 상위 앱에서 하나의 `Arc<OfflineServer>`를 공유한다.

## 검증과 아직 같다고 주장하지 않는 부분

자체 Rust 시험은 고정 시계·식별자 및 자체 소유 루프백 동적 포트로 실행한다. `/api/package` 실제 TCP 응답 전체의 상태줄·헤더 순서·Date·Content-Length·본문 바이트, API 경로 구분, HTML 메서드 오류, Host·Origin 거절, 메일함 전달·확인·만료·조회 순서를 검사한다. 원본에서 별도로 기록한 전체 HTTP 재생 통과나 `rust-anything gate` 통과를 이 자체 시험 수로 대신하지 않는다.

`with_static_root(path)`가 없으면 `/`, `/chart-first.html`, JS 및 파일 경로는 기존처럼 404다. 설정하면 GET/HEAD에 정적 파일·리다이렉트·디렉터리 목록 거절·조건부 조회를 적용한다. 정적 루트를 켠 경우 원본 H의 PUT은 404이고 나머지 미지원 메서드는 501이다. 현재 원본 기록 환경과 Server까지 맞추려면 `.with_server_header("SimpleHTTP/0.6 Python/3.14.4")`를 함께 지정한다. 기존 기본값 3.14.0을 자동 변경하지 않는다. 원본 38사례 두 번의 정확 기록과 실제 TCP 대조는 [정적 검증 결과](../verification/static-page/RESULTS.md)에 있다. 동적인 실시간 공급처 연결이나 앱 실행기의 정적 루트 옵션 추가는 이번 단위의 범위가 아니다.

임의 입력의 다음 차이는 남아 있다: Python의 `NaN`/`Infinity` 입력 허용 및 응답 시 오류 처리, 고립 UTF-16 surrogate, 128단계를 넘는 JSON, BOM 없는 UTF-16/32 자동 판별, Python 특유의 기형 HTTP 구문 허용·오류 설명 전체, 특수 URL 구문 전체, Python 버전에 따른 HTML 오류 템플릿 차이. 크기 미만의 미완성 본문은 안전을 위해 3초 후 400으로 끝내며 원본의 무기한 대기와 다르다. 부동소수점의 기본 표기·지수 부호/두 자리 표기는 맞추지만 모든 IEEE 값에 대한 원본 전수 대조는 하지 않았다. 정상 유한 JSON 외 입력까지 완전 호환이라고 주장하지 않는다.

오프라인 실행:

```sh
cargo test --offline --manifest-path rust/offline-server/Cargo.toml
cargo clippy --offline --manifest-path rust/offline-server/Cargo.toml --all-targets -- -D warnings
rustfmt --check --edition 2024 rust/offline-server/src/lib.rs rust/offline-server/src/control.rs rust/offline-server/src/transport.rs rust/offline-server/src/main.rs rust/offline-server/src/tests.rs
```
