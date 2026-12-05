# pattern-async 공개 접점

`scripts/pattern_async.py`(269행)의 비동기 패턴 작업함, 제출 시점 고정 문맥,
`GET /api/pattern-jobs` 응답 계약을 옮긴 독립 크레이트다. 제품 연결은 상위 서버 루트가
한다. 이 크레이트는 네트워크·공급처·개인 설정·운영 DB를 스스로 열지 않는다.

## 최초 공개접점

```rust
use chart_pattern_async::{
    attach_frozen, context, fingerprint, placeholder, AsyncPatterns, AttachFn, Clock,
    Context, ContextFn, Error, EvidenceFn, Family, FeatureSlot, IdSource, Options,
    PatternExecutor, PatternJobsApi, PatternServices, PublisherExecutor, ServiceStack,
    DEFAULT_MAX_JOBS, DEFAULT_MAX_QUEUE, DEFAULT_TTL, FAMILIES, RETRY_AFTER_MS,
};
```

## 계열과 결과 필드

`FAMILIES`는 원본과 같은 다섯 쌍이다. 순서가 결과 키 순서와 중복 키 판정에 쓰인다.

| 결과 필드 | `Family` | 게이트(원본) |
|---|---|---|
| `patternAnalysis` | `Horizontal` | `pattern_service.enabled` |
| `flagAnalysis` | `Flag` | `flags_enabled` |
| `triangleAnalysis` | `Triangle` | `triangles_enabled` |
| `structureAnalysis` | `Structure` | `structures_enabled` |
| `structureEvidenceV2` | `Evidence` | `structure_evidence_v2_enabled` |

`FeatureSlot { field, family }`는 `_context`가 고정하는 한 쌍이다.
`enabled_features(gate)`는 게이트가 켜진 슬롯을 `FAMILIES` 순서로 고른다.

## 주입 경계

### `PatternServices`

원본 `_context`·`_placeholder`·`_attach_frozen`이 읽는 모듈 전역을 대신한다.

```rust
pub trait PatternServices: Send + Sync {
    fn gate(&self, family: Family) -> Result<bool, Error>;
    fn shared_enabled(&self) -> Result<bool, Error>;
    fn supported(&self, symbol: &str, timeframe: &str, family: Family) -> bool;
    fn evidence_supported(&self, symbol: &str, timeframe: &str) -> bool;
    fn freeze(&self) -> Result<Arc<dyn PatternExecutor>, Error>;
    fn settings(&self, symbol: &str, timeframe: &str) -> Result<Value, Error>;
    fn evaluate_evidence(&self, payload: &Value) -> Result<Value, Error>;
}
```

- `gate`는 원본처럼 매번 호출된다. `ServiceStack`은 `chart-service-policy::Policy`의
  `horizontal_patterns`·`flag_patterns`·`triangle_patterns`·`structure_patterns`·
  `structure_evidence_v2`를 그대로 쓴다.
- `shared_enabled`는 `Policy::shared_cache`다.
- `supported`는 `chart-pattern-api::supported`를 쓴다(일봉·M5/M15/M30/H1/H2/H4,
  코인은 깃발·삼각·구조만).
- `evidence_supported`는 원본 `structure_evidence_supported`와 같다(일봉, `^` 아님,
  코인 아님).
- `freeze`가 제출 시점의 저장소 참조를 고정한다. 반환한 실행기는 그 저장소만 써야 한다.
- `settings`는 수평선 계열이 켜졌고 저장소가 필요할 때만 호출된다. 원본은
  `store.lock` 안에서 `pattern_service.get_settings`의 깊은 복사본을 만든다.
  `ServiceStack`은 `MarketStore::get`이 돌려준 값을 `chart-pattern-api::settings`로
  정규화한다.

### `PatternExecutor`

```rust
pub trait PatternExecutor: Send + Sync {
    fn evaluate(&self, family: Family, payload: &Value, levels: Option<&Value>)
        -> Result<Value, Error>;
}
```

계산·게시는 이 크레이트에 다시 구현하지 않는다. `PublisherExecutor`가
`chart-pattern-publish::PatternPublisher::evaluate_family_with_levels`를 호출하고,
`ServiceStack`이 그 실행기를 `freeze`로 돌려준다. `levels`는 수평선에만 전달된다.

### `ServiceStack`

```rust
let services = ServiceStack::new(policy, store, publisher, evidence);
```

- `store`와 `publisher`는 **같은 `Arc<MarketStore>`**로 만들어야 한다. `PatternPublisher`는
  저장소를 공개하지 않으므로 이 불변조건은 호출자가 지킨다.
- `publisher`는 `chart-pattern-publish::PatternPublisher`다. 수평선 기본 계산과
  주입된 깃발·삼각·구조 엔진의 게시를 그대로 쓴다.
- `evidence`는 아직 제품 계산기가 없는 구조 근거 v2의 주입 지점이다. `None`이면
  `Error::EvidenceUnavailable`이고, 작업자에서는 원본처럼 `calculation-error`로 마스킹된다.
- `ServiceStack`은 개인 설정 파일을 직접 읽지 않는다. `Policy`를 어떻게 만들지는
  서버 루트가 정한다.

### 구조 근거 v2

이 단위는 `structureEvidenceV2`의 계산기를 옮기지 않는다. 원본의 자리 표시자
(`computing`/`unsupported`/`shared-cache-disabled`), 비동기 실행, `paused`가 아닌
계산 오류 마스킹만 맡는다. 계산기는 `EvidenceFn`으로 주입한다.

## 제출 시점 고정 문맥

### `context(services, payload) -> Result<Context, Error>`

원본 `_context`와 같은 순서다.

1. 게이트가 켜진 기능을 `FAMILIES` 순서로 모은다.
2. `shared_enabled`를 읽는다.
3. 공유가 켜졌고 근거 v2가 아닌 기능이 하나라도 있으면 `symbol`을 읽고, 지원되는
   비근거 기능이 있을 때만 `freeze`로 저장소 참조를 고정한다.
4. 수평선이 기능 목록에 있으면 `settings`로 그 시점의 설정을 복사한다.

공유가 꺼졌거나 근거 v2만 켜졌으면 `symbol`을 읽지 않는다(원본의 단락 평가와 같다).
`Context { features, shared, executor, levels }`는 `Clone`이며 작업자에게 그대로 넘어간다.

### `placeholder(services, payload, family, shared) -> Result<Value, Error>`

- 키 순서: `enabled`, `sourceStatus`, `symbol`, `timeframe`, `tf`, `dataRevision`,
  `sourceFetchedAt`.
- 근거 v2가 미지원이면 `sourceStatus=unsupported`, `reason=stock-daily-only`.
- 그 밖에 공유가 꺼졌으면 `enabled=false`, `sourceStatus=shared-cache-disabled`.
- 지원되지 않으면 `sourceStatus=unsupported`.
- 그 밖에는 `sourceStatus=computing`.

### `attach_frozen(services, payload, context) -> Result<Value, Error>`

원본 `_attach_frozen`과 같다. 기능마다 자리 표시자를 만들고, `computing`일 때만
근거 v2 또는 `context.executor`로 계산한다. 수평선은 `context.levels`를
`levels_override`로 넘긴다. 공급처·달력을 다시 부르지 않는다.

### `fingerprint(payload, context, now) -> Result<String, Error>`

원본 `_fingerprint`와 같은 SHA-256(16진 64자)이다. 입력은 다음뿐이다.

- `symbol`, `tf`, `source`, `candles`, `dataRevision`, `snapshotId`, `fetchedAt`,
  `lastConfirmedTime`, `snapshotEligible`, `stale`, `lastError`,
  `nextConfirmationAt`, `confirmedPolicy`, `adjustmentPolicy`
- `marketSession`의 `state`, `source`, `scope`, `sessionDate`, `lastSessionEnd`
- `features`, `shared`, `levels`
- `provisionalTimeEligible`: `0 <= now - fetchedAt <= 90`

정렬 키·공백 없는 구분자·비ASCII 보존·CPython 실수 표기를 쓴다. 지문 21건이 원본과
바이트 단위로 같다(`tests/original_parity.rs`).

## `AsyncPatterns`

```rust
pub fn new(services: Arc<dyn PatternServices>) -> Self;
pub fn with_options(services: Arc<dyn PatternServices>, options: Options)
    -> Result<Self, Error>;
pub fn with_context_fn(self, context_fn: ContextFn) -> Self;
pub fn with_attach_fn(self, attach_fn: AttachFn) -> Self;
pub fn attach(&self, payload: &Value) -> Result<Value, Error>;
pub fn get(&self, ident: &str) -> Result<Option<Value>, Error>;
pub fn join(&self);
pub fn shutdown(&self, wait: bool, timeout: Option<Duration>);
pub fn snapshot(&self) -> Value;
```

- 기본값: 작업 64, 대기열 16, TTL 300초. `max_jobs < 1 || max_queue < 1 || ttl <= 0`이면
  `Error::InvalidLimits`(`invalid-pattern-job-limits`)다.
- 시계(`f64` 초), 식별자 생성기, 컨텍스트 함수, 계산 함수는 모두 주입한다.
  기본 식별자는 OS 난수 16바이트의 소문자 16진 32자다.
- `attach`는 기능이 없으면 입력과 같은 값의 사본을 돌려준다. 자리 표시자가 모두
  `computing`이 아니면 작업을 만들지 않는다.
- 지문이 같으면 기존 작업을 LRU 뒤로 옮기고 그 공개 상태를 돌려준다.
- 새 작업은 `max_jobs`와 대기열 `max_queue`를 넘으면 만들지 않고
  `{"state":"error","error":{"kind":"busy"}}`를 돌려준다. 대기 중 작업은 밀어내지 않는다.
- 작업자는 하나이고 FIFO다. 작업 상태는 `pending` → `ready`|`error`다.
- `ready`는 `fields`를, `error`는 `error.kind`를 싣는다. 계산 예외 문구·이전 타임라인은
  응답에 넣지 않는다.
- `get`은 32자 소문자 16진 ID만 받는다. 형식이 틀리면 `Error::InvalidJobId`이고,
  없거나 TTL로 만료됐으면 `Ok(None)`이다.
- TTL은 `now - updatedAt >= ttl`인 완료 작업만 제거한다. `ttl` 정확히 경계도 제거한다.
- `shutdown(false)`는 대기 항목을 `closed` 오류로 바꾸고 새 작업을 거절한다.
  진행 중 작업은 끝까지 계산되어 `ready`가 될 수 있다. `wait=true`면 작업자 종료를
  기다린다. `timeout`은 그 대기의 상한이다.
- `join()`은 투입한 작업과 종료 표식이 모두 끝날 때까지 기다린다. 원본 시험의
  `queue.join()`에 해당한다.
- `snapshot()`은 시험·진단용 상태 사본이다. 원본에는 없는 공개 접점이며 제품 응답에는
  쓰지 않는다.
- `Drop`은 `shutdown(false)`를 부른다. 원본의 `atexit` 등록과 같은 역할이다.

### `Options`

```rust
pub struct Options {
    pub clock: Clock,          // Arc<dyn Fn() -> f64 + Send + Sync>
    pub ids: IdSource,         // Arc<dyn Fn() -> String + Send + Sync>
    pub max_jobs: usize,
    pub max_queue: usize,
    pub ttl: f64,
}
```

## HTTP 경계

`PatternJobsApi`는 `chart-offline-server::ServiceRoutes`를 구현한다.

| 경로 | 메서드 | 결과 |
|---|---|---|
| `/api/pattern-jobs` | GET | `200` 작업, `400 invalid-pattern-job-id`, `404 pattern-job-not-found` |
| 그 밖의 경로 | — | `None`(다른 서비스가 처리) |

검사 순서는 원본과 같다.

1. `urlparse` 경로가 `/api/pattern-jobs`인가. 아니면 `None`.
2. `chart-analysis-jobs::local`의 Host·Origin·Sec-Fetch-Site 검사. 실패는
   `403 {"kind":"same-origin-required"}`.
3. `GET`이 아니면 `405 {"kind":"method-not-allowed"}`.
4. 쿼리의 `id` 값이 정확히 하나가 아니면 `400 {"kind":"invalid-pattern-job-id"}`.
5. `AsyncPatterns::get`이 `InvalidJobId`면 400, 없으면 404, 있으면 200.

원본 `parse_qs(..., keep_blank_values=True)`를 그대로 옮겼다. `?id`, `?id=`, `?id=a&id=`,
중복 `id`, 퍼센트 디코딩, `+`→공백, 잘못된 퍼센트, UTF-8 대체 문자를 포함한다.
`;매개변수`는 `urlparse`처럼 경로에서 제거한다.

응답 헤더 순서는 `chart-analysis-jobs::AnalysisReply`와 같다:
`Content-Type`, `Content-Length`, `Cache-Control: no-store`. 와일드카드 CORS 헤더는
만들지 않는다. GET에는 세션 토큰을 요구하지 않는다(원본과 같다).

`ServiceRoutes::body_limit`는 0이다(GET만 받는다). `response`는
`ServiceReply::Analysis`를 돌려준다.

## 서버 연결 계약

```rust
let store = Arc::new(MarketStore::open(&cache_path)?);
let publisher = Arc::new(PatternPublisher::new(Arc::clone(&store)));
let services: Arc<dyn PatternServices> =
    Arc::new(ServiceStack::new(policy, Arc::clone(&store), publisher, evidence));
let jobs = Arc::new(AsyncPatterns::new(services));
let api = PatternJobsApi::new(Arc::clone(&jobs));
// 서버 루트: OfflineServer::with_service(Arc::new(api))
```

- 세션 토큰·동의·조회 콜백은 `analysis-jobs`/`pattern-api`가 이미 맡는다. 이 API는
  `/api/analysis-session`을 만들지 않는다.
- `ServiceRoutes`는 현재 단일 서비스 슬롯이다. `/api/pattern-jobs`만 이 API로 보내는
  합성 라우터는 서버 루트가 둔다.
- 원본 모듈 전역 `JOBS`와 `atexit`는 만들지 않는다. 호출자가 `Arc<AsyncPatterns>`를
  소유하고 종료 시 `shutdown` 또는 `Drop`을 쓴다.

## 재사용과 교체 불가 범위

재사용한 것:

- `chart-analysis-jobs`: `local`(Host·Origin·Sec-Fetch-Site), `AnalysisReply`(헤더 순서·본문).
- `chart-pattern-api`: `supported`, `settings`, `settings_key`.
- `chart-pattern-publish`: `Family`, `PatternPublisher::evaluate_family_with_levels`.
- `chart-service-policy`: `Policy`, `Feature`.
- `chart-market-store`: `epoch`, `MarketStore`.

그대로 쓸 수 없어 이 크레이트에 둔 것:

- 작업 ID는 원본 `token_hex(16)`의 32자 소문자 16진수다. `chart-analysis-jobs`의
  `random_job_id`는 24자 URL-안전 식별자라 `get`의 32자 검사와 맞지 않는다. 그래서
  `getrandom` 16바이트를 소문자 16진수로 쓰는 생성기를 이 크레이트에 둔다.
- `pattern_service.evaluate`의 계산·게시 본문은 `chart-pattern-publish`가 이미 맡는다.
  이 크레이트는 그 실행기를 `freeze`로 고정하고 `levels_override`만 넘긴다.
- `structureEvidenceV2` 계산기는 아직 제품 이식이 진행 중이므로 `EvidenceFn`으로만 둔다.

## 알려진 차이

- 원본 `attach`는 `dict(payload)` 얕은 복사라서 중첩 `candles`를 호출자와 공유한다.
  이식은 `Value` 전체를 복제하므로 중첩 공유가 없다. 작업자에게 넘기는 스냅숏은
  원본도 `deepcopy`라서 같다.
- 기능이 없을 때 원본은 입력 객체 자체를 돌려주고(`output is data`), 이식은 같은 값의
  사본을 돌려준다. HTTP·계산 결과는 같다.
- `_fingerprint`의 신선도는 Python의 naive ISO 시각을 호스트 시간대로 해석한다.
  이식은 `chart_market_store::epoch`를 써서 오프셋 없는 시각을 `fresh=false`로 본다.
  제품 `fetchedAt`은 항상 오프셋을 가진다.
- Python `json.dumps(allow_nan=False)`가 거부하는 NaN/Infinity는 Rust JSON 값으로
  표현할 수 없다. 제품 자료에는 없다.
- `snapshot()`은 추가 진단 접점이다.
- `ServiceStack::settings`는 항목이 truthy 비객체일 때 Python의 `AttributeError` 대신
  `None`으로 본다. 제품 설정은 객체다.
- 주입 콜백의 panic은 Python `except Exception`처럼 `calculation-error`로 바뀌지 않는다.
  작업자 스레드가 풀리지 않으므로 콜백은 반드시 `Err(Error)`를 돌려줘야 한다.
- 구조 근거 v2 계산기와 실제 서버 루트·세션 발급·화면 전환은 이 단위에 없다.
