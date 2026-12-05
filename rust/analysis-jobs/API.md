# analysis-jobs 공개 접점

`scripts/analysis_jobs.py`의 비동기 조회 작업 상태와 HTTP 경계를 옮긴 독립 크레이트다.
제품 경로는 이 크레이트를 직접 호출하며 Python·JS·네트워크·DB·환경 변수·사용자 설정을
읽지 않는다. 서버 루트와 실제 수집 콜백 연결은 상위 작업(리드)이 맡는다.

## 최초 공개접점

```rust
use chart_analysis_jobs::{
    AnalysisApi, AnalysisJobs, AnalysisReply, JobFn, Lookup, LookupError,
    QueueBusy, Runtime, local, random_token, session_matches,
};
```

- `AnalysisJobs`: 메모리 작업 등록부. `submit(symbol, timeframe, force, job)`은 즉시
  `202` 본문이 될 작업 사본을 돌려주고, 같은 `(symbol, timeframe)`의 진행 중 작업이
  있으면 새 작업을 만들지 않고 기존 사본을 돌려준다. `get(job_id)`은 완료·실패 작업을
  `updatedAt` 기준 300초까지 보존하고 그 뒤에는 `None`이다.
- `JobFn = Arc<dyn Fn(bool) -> Result<Value, LookupError> + Send + Sync>`: 등록부가
  호출자 스레드 밖에서 한 번 실행한다. 인자는 제출 때의 `force`다.
- `Lookup`: 승인된 단일 조회 콜백. `lookup(symbol, timeframe, force, background)`를
  받고, 이 크레이트는 항상 `background=true`로 호출한다. `timeframe`은 `D`/`W`/`M`/`H4`
  검증을 통과한 값이며, 원본처럼 `H4`만 분봉 조회를 고르는 판단은 콜백 구현이 맡는다.
- `AnalysisApi`: HTTP 경계. `new(jobs, token, consent, lookup)`은 세션 토큰, 수집 동의
  여부, 조회 콜백을 모두 명시적으로 받는다. 기본값으로 실제 수집을 시작하는 경로는 없다.
- `Runtime { clock, ids, busy }`: 시계, 작업 식별자 생성, 큐 초과 오류 생성을 주입한다.
  `Runtime::default()`만 시스템 시계·OS 난수·기본 `QueueBusy`를 쓴다.
- `random_token()`: 원본 모듈의 `SESSION_TOKEN = token_urlsafe(32)`에 해당하는 43자
  URL-안전 토큰을 만든다. 토큰 자체는 호출자가 `AnalysisApi::new`에 주입한다.
- `local(request, port)`, `session_matches(expected, supplied)`: 원본 `_local`,
  `compare_digest` 검사를 그대로 노출한다. 다른 로컬 API가 같은 세션 규칙을 쓸 때 재사용한다.

```rust
let jobs = Arc::new(AnalysisJobs::with_runtime(runtime));
let api = AnalysisApi::new(Arc::clone(&jobs), token, move || consent, lookup);
let service: Arc<dyn ServiceRoutes> = Arc::new(api);
// 서버 루트가 service를 등록한다. 이 크레이트는 전역 등록부를 만들지 않는다.
```

`AnalysisApi`는 `chart_offline_server::ServiceRoutes`를 구현한다. 기존 `handle` 시그니처
`(request, path, query, port) -> Option<(u16, Value)>`를 유지하면서, 헤더 순서를 고르는
`response(...) -> Option<ServiceReply>`에서는 `ServiceReply::Analysis`를 돌려준다. 이는
원본 `_reply`의 분석 응답 헤더 순서(`Content-Type`, `Content-Length`, `Cache-Control`)다.
`ServiceRoutes`가 넘기는 `path`는 `urlsplit` 경로이므로, 원본 `urlparse`처럼 마지막 경로
요소의 `;매개변수`를 `parsed_path`로 제거한 뒤 라우팅한다. 전송 헤더를 직접 조립하는
호출자는 `AnalysisApi::route(...) -> Option<AnalysisReply>`와
`AnalysisReply::headers(body_len)`을 쓴다. 와일드카드 CORS 헤더는 만들지 않는다.

## HTTP 계약

| 경로 | 메서드 | 결과 |
|---|---|---|
| `/api/analysis-session` | GET | `200 {"sessionToken": token}` |
| `/api/analysis-jobs` | POST | `202` 작업(queued), `400 invalid-request`, `503 queue-busy` |
| `/api/analysis-jobs/{jobId}` | GET | `200` 작업, `404 {"kind":"job-not-found"}` |

경로가 위 셋에 해당하지 않으면 `route`는 `None`이다. 해당 경로는 다음 순서로 검사한다.

1. `local`: `Host`가 `127.0.0.1:{port}` 또는 `localhost:{port}`이고, `Origin`이 없거나
   비었거나 `http://{Host}`이며, `Sec-Fetch-Site`가 없거나 `none`/`same-origin`이다.
   아니면 `403 {"kind":"same-origin-required"}`.
2. 수집 동의 `consent()`가 false이면 `503 {"kind":"shared-cache-disabled"}`.
3. 세션 GET이 아니면 `X-Chart-Session`이 128자 이하 ASCII이고 토큰과 상수 시간 비교로
   같아야 한다. 아니면 `403 {"kind":"session-required"}`.
4. 작업 ID GET이면 등록부 조회, 그 밖에는 `POST /api/analysis-jobs`만 허용하고
   나머지는 `405 {"kind":"method-not-allowed"}`.

POST 본문은 `Content-Length`가 1 이상 1024 이하이고 `Content-Type`의 `;` 앞이 정확히
`application/json`일 때만 읽는다. JSON 객체의 `symbol`은 1~80자 문자열, `timeframe`은
`D`/`W`/`M`/`H4`(기본 `D`), `force`는 JSON 불리언(기본 false)이다. 실패는 모두
`400 {"kind":"invalid-request"}`다.

## 작업 상태

- 상태: `queued` → `running` → `done`|`failed`. `done`은 `result`, `failed`는 `error`를
  `updatedAt` 뒤에 붙인다.
- `failed.error`: `{"kind": code 또는 "provider", "upstreamStatus": code=="queue-busy"이면
  null, "retryAt", "lastSuccessAt", "stale": true}`. `LookupError`의 네 선택 필드가
  원본 예외 속성을 대신한다.
- 활성 작업 상한 32, 전체 작업 상한 64. 전체 상한에서 완료·실패 작업이 하나도 없으면
  `QueueBusy`이고, 있으면 `updatedAt`이 가장 이른 완료 작업을 지운다(동시각은 등록 순).
- 완료·실패 작업은 `updatedAt`에서 300초 **초과**일 때만 만료된다. 정확히 300초는 남는다.
- `submit`의 `force`는 작업 키나 중복 재사용 판정에 쓰이지 않는다. 원본과 같이 진행 중
  같은 키의 두 번째 제출은 새 `force`를 무시하고 기존 작업을 돌려준다.
- `QueueBusy`: `code="queue-busy"`, `status=503`, `retry_after=2`,
  `reason="busy"`, `message="조회 작업 진행 중 · 잠시 후 다시 확인하세요."`,
  `retry_at`은 주입 시계 기준 ISO-8601 UTC다.

## 안전 경계

- 네트워크·공급처·운영 DB·파일·환경 변수·사용자 설정을 읽지 않는다.
- 라우트 등록과 수집 동의·조회 콜백은 호출자가 명시해야 한다. 이 크레이트 안에는
  실제 수집을 시작하는 기본 콜백이나 전역 등록부가 없다.
- 작업은 메모리에만 있고 서버 재시작으로 사라진다(원본과 같다).
- 토큰은 ASCII여야 한다. 작업 식별자는 주입 생성기가 유일하게 만든다고 가정한다.
- 원본과 알려진 차이: Python `json.loads`가 받는 `NaN`/`Infinity`와 짝 없는 서로게이트
  문자열은 Rust JSON 파서가 거부하므로 `400`이 된다. 실패 속성은 임의 객체가 아니라
  `code`/`status`/`retry_at`/`last_success_at` 네 필드로 형을 고정했다. 콜백 panic은
  원본 `Exception`처럼 `failed`로 바뀌지 않으므로 콜백은 `Err(LookupError)`를 돌려줘야 한다.
- 원본 대조는 `verification/`의 두 번 기록과 `tests/original_parity.rs`가 맡는다.

## 서버 연결 시 주의

- 세션은 하나만 만든다. `rust/pattern-api`도 `/api/analysis-session`을 제공하므로,
  두 서비스를 함께 등록할 때 각자 토큰을 만들거나 같은 경로를 두 번 가로채면 안 된다.
  서버 루트는 하나의 토큰을 만들어 `AnalysisApi`와 기존 패턴 서비스에 같이 주입하거나,
  한쪽의 세션 라우트를 제거해야 한다.
- `ServiceRoutes`는 현재 단일 서비스 슬롯이다. 패턴·분석을 함께 연결하려면 경로별
  디스패치를 하는 합성 라우터를 서버 루트 쪽에 두고, 분석 경로만 이 `AnalysisApi`로
  보낸다. 이 크레이트는 전역 등록부를 만들지 않는다.
