# task-49 공개 접점

작업 범위는 `scripts/market_cache.py:103–260`의 `MarketCache` 라이브러리다. 실제 수집기·설정·동의 확인·전역 서비스 생성은 하지 않는다. 호출자가 동의와 시장 원천을 확인한 뒤 명시적으로 생성·호출한다. 계산 버전은 `chart_market_store::CALCULATION_VERSION`을 그대로 사용한다.

## 공개 API

- `MarketCache::open(path: &Path, config: CacheConfig) -> Result<MarketCache, CacheError>`
- `CacheConfig { clock: Clock, wait_seconds: f64, stale_wait_seconds: Option<f64>, busy_factory: BusyFactory }`, 기본 대기는 15초, 오래된 저장값이 있으면 기본 짧은 대기는 `min(4, wait_seconds)`다.
- `BusyFactory = Arc<dyn Fn(&str) -> QueueBusy + Send + Sync>`: 캐시와 스케줄러 모두 같은 생성기를 사용한다. 기본 생성기는 원본처럼 실제 UTC 시각에 2초를 더하며, 시험에서는 `retry_at`까지 명시해 전체 응답을 비교한다.
- `Clock = Arc<dyn Fn() -> f64 + Send + Sync>`: 초 단위 시계 주입.
- `Source = Arc<dyn Fn(bool) -> Result<Value, JobError> + Send + Sync>`: `force`를 받고 다시 호출 가능한 수집기. `CollectionDeferred`는 기존 스케줄러의 표식을 그대로 전달해 작업을 이어 간다.
- `CachePredicate = Arc<dyn Fn(&Value) -> Result<bool, JobError> + Send + Sync>`
- `LookupOptions { force, background, prefer_stale, priority: Option<i64>, cache_ok: Option<CachePredicate>, owner: Option<Owner> }`
- `lookup(&self, provider, symbol, timeframe: &str, source: Source, options: LookupOptions) -> Result<Value, CacheError>`
- `key(&self, provider, symbol, timeframe: &str) -> String`, `lane(provider, timeframe: &str) -> String`
- `stale(&self, key: &str, error: QueueBusy, force: bool) -> Result<Value, CacheError>`
- `store(&self) -> Result<Arc<MarketStore>, CacheError>`, `scheduler(&self) -> &RequestScheduler`
- `snapshot(&self) -> Value`, `close(&self) -> Result<(), CacheError>`: 종료 호출마다 워커별로 최대 2초 기다린다. 첫 종료가 한도에 걸려도 다음 종료가 다시 기다리며, 콜백이 끝난 뒤에만 저장소를 해제한다. 자기 워커에서의 종료는 `RuntimeError`에 대응하는 실패로 반환하고 저장소는 그대로 둔다. [종료 검증](<VERIFICATION.md>)의 `termination` 사례가 원본 두 번과 대조한다.
- `diagnostics(enabled: bool, instance: Option<&MarketCache>) -> Value`: 비활성일 때 생성·DB 접근 없이 `{"enabled":false}`.
- `CacheError { error: Box<JobError>, last_success_at: Option<Value>, name: String }`: 원래 오류 객체와 성공 시각을 보존한다. `named`, `from_job`, `to_json`을 제공한다. 공급처 오류는 오래된 성공값으로 숨기지 않는다. 공급처별 오류 이름은 `CacheError::named`로 지정해 `JobError::from_error`에 넣으며, 임의 Rust 오류는 원래 객체를 보존하되 이름을 `Error`로 표시한다.

## 보존 계약

저장 키는 `provider|symbol|tf|adjusted|19d78485acc29f2f`이며 구분자·대소문자·원천을 바꾸지 않는다. 일/주/월과 분봉의 대기열만 분리한다. 저장·개정 지문은 `chart-market-store`를 직접 쓴다. JSON 객체 순서·정수/실수·UTF-8을 보존한다. 제품 경로는 Python/JS·하위 프로세스·네트워크를 사용하지 않는다.

`close`는 먼저 스케줄러를 닫고 실행 중 작업이 남으면 저장소를 유지한다. 실행 중 콜백도 저장소 소유권을 갖는다. 작업이 끝난 뒤 `close`를 다시 호출하면 저장소를 해제한다. 자기 워커에서의 종료 오류도 저장소를 닫지 않는다. 직접 꺼낸 `Arc<MarketStore>`의 수명은 호출자 책임이다.

## 검증

서로 별도인 임시 SQLite에서 원본 두 번과 Rust를 직접 함수 호출로 대조했다. 응답 전체, 오류와 성공 시각, UTF-8 저장 TEXT, 개정 행, 수집기·검사 콜백 수, 확정된 실행 순서를 비교한다. 종료 3사례는 두 번의 2초 조인, 세 번째 조인 중 해제 뒤 저장 TEXT·저장소 해제, 자기 스레드 종료의 잡음/전달과 저장소 생존을 추가로 비교한다. 동기 이벤트를 사용하며 운영 설정·DB·공급처에는 접근하지 않는다. 자세한 사례와 한계는 [검증 기록](<VERIFICATION.md>)을 본다.

시각은 `chart_market_store::epoch`를 직접 호출한다. 독자 시각 변환이나 계산 버전 재산출은 없다. `services()`의 묵시적 전역 생성과 `enabled()`의 환경/사용자 설정 읽기는 이 라이브러리에 두지 않고, `open`과 `diagnostics(enabled, instance)`의 명시 인자로 치환했다.
