# 보조 조회 API — 독립 Rust 단위

시그널 스냅샷·즉석 백테스트·모니터 상태/설정/제어/이벤트의 값 계산과 경계를 제공한다. 독립 `[workspace]`이며 루트 작업공간·앱·설치본을 바꾸지 않는다. 제품 경로에서 Python·외부 명령·환경 설정 탐색·공급처 호출·감시 스레드를 사용하지 않는다.

## 공개 API

```rust
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type Lookup = Arc<dyn Fn(&str) -> Result<Value, BacktestError> + Send + Sync>;
pub type MonitorFactory = Arc<dyn Fn() -> Result<Monitor, MonitorError> + Send + Sync>;

impl AuxApi {
    pub fn new(clock: Clock, lookup: Lookup, token: String,
        monitor_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
        cache_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
        factory: MonitorFactory, snapshot_limit: usize) -> Self;
    pub fn route(&self, request: &Request, path: &str, query: &str,
        port: u16) -> Option<(u16, Value)>;
}
impl ServiceRoutes for AuxApi { /* body_limit, handle, response */ }

pub fn validate_signal(payload: &Value) -> Vec<String>;
impl SnapshotStore {
    pub fn new(limit: usize, clock: Clock) -> Self;
    pub fn put(&self, payload: &Value) -> Result<Value, String>;
    pub fn get(&self, ticker: &str, timeframe: Option<&str>) -> Option<Value>;
    pub fn clear(&self);
}
pub fn backtest(frame: &Value) -> Result<Value, BacktestError>;
pub struct P4Event { pub side: String, pub price: f64 }
pub fn p4_simulate(dates: &[String], opens: &[f64], closes: &[f64],
    events: &BTreeMap<String, P4Event>, commission_bps: f64,
    sell_tax_bps: f64, slippage_bps: f64)
    -> Result<(Vec<f64>, Vec<i32>), BacktestError>;
pub fn p4_metrics(equity: &[f64], held: &[i32]) -> Result<Value, BacktestError>;
impl Monitor {
    pub fn new(store: Arc<MarketStore>, clock: Clock, triangles: bool)
        -> Result<Self, MonitorError>;
    pub fn status(&self) -> Result<Value, MonitorError>;
    pub fn control(&self, action: &str) -> Result<Value, MonitorError>;
    pub fn configure(&self, body: &Value) -> Result<Value, MonitorError>;
    pub fn events(&self, cursor: i64) -> Result<Value, MonitorError>;
}
pub fn parse_python_json(text: &str) -> serde_json::Result<Value>;
pub fn response_bytes(value: &Value) -> serde_json::Result<Vec<u8>>;
```

`BacktestError`는 `message`, `kind`, `upstream_status`, `retry_at`, `last_success_at` 공개 필드와 `new`, `response`를 제공한다. 뒤 두 필드는 `Option<Box<Value>>`다. `MonitorError`는 `Invalid`, `Conflict`, `Storage(String)`이다. 본문 한도는 스냅샷 65,536바이트, 모니터 32,768바이트다.

## 앱 연결 계약

- `OfflineServer::with_service(Arc::new(aux))`로 연결한다. 다른 서비스와 합칠 때 `body_limit`의 합성 및 `response`의 첫 일치 전달은 앱 담당자가 처리한다.
- `clock`은 UTC 초, `lookup`은 `market_lookup`의 `candles`, `state`, `marks`, `symbol`, `name`을 모두 갖춘 저장/합성 프레임이다. 이번 단위는 조회를 지시하지 않는다.
- 세션 토큰은 앱의 기존 분석 세션과 같은 값을 넘긴다. `chart-analysis-jobs::local/session_matches`를 재사용한다.
- 기능 동의와 공유 캐시 동의는 앱이 현재 상태 조회 콜백으로 주입한다. 이 단위는 `market-cache`를 열거나 수집기를 시작하지 않는다. 이미 열린 공유 캐시의 `store()`를 팩터리에 전달할 수 있다.
- 모니터 팩터리는 **같은 출처·기능 동의 검사 뒤, 세션 토큰 검사 전** 한 번 호출된다. 세션 거절도 원본처럼 초기 DB가 생길 수 있다. 출처/동의 거절에는 DB가 생기지 않는다.
- `Monitor::new`는 초기 상태를 실제로 저장한다. 읽기처럼 보이는 최초 상태 요청에도 초기 저장 부작용이 있다. 스냅샷은 메모리 전용이다.
- 실제 감시자는 포함하지 않는다. `start`는 영속 상태만 켜며 `workerState`는 `waiting-worker`다. 실행 중인 감시자를 주장하지 않는다.

## 원본 경로 구별

`/api/backtest`는 [대시보드 원본](<../../scripts/serve_dashboard.py#L255-L291>)의 `backtest` → [거래 계산 원본](<../../scripts/trades_p3.py#L93-L186>)을 사용한다. 별도 [P4 원본](<../../scripts/backtest_p4.py>)은 이 API에서 호출하지 않는다. 혼동하지 않도록 둘을 따로 이식하고 따로 대조했다.

원본 대시보드는 비유한 값을 거절하지 않고 `NaN`/`Infinity`를 JSON 본문에 출력한다. 완전한 JSON 규격은 아니지만 원본 동작이므로 그대로 보존한다. `serde_json::Value`에는 비유한 숫자가 없어서 내부적으로 한 필드 객체 `{"__aux_nonfinite_number__":"NaN"}`를 사용한다. 이 표현은 **내부 전달 전용**이며 `response_bytes` 또는 `ServiceRoutes::response`가 원래 숫자 토큰으로 바꾼다. 일반 `serde_json::to_vec`로 전송하면 안 된다. 이 예약 객체와 사용자 자료 충돌은 미검증 범위다.

## 검증 명령

```sh
.venv/bin/python -B rust/aux-api/oracle/record.py
.venv/bin/python -B rust/aux-api/oracle/p4.py
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --locked --manifest-path rust/aux-api/Cargo.toml
cargo fmt --manifest-path rust/aux-api/Cargo.toml --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --locked --manifest-path rust/aux-api/Cargo.toml --all-targets -- -D warnings
```

대조 수·지문·한계는 [검증 기록](<VERIFICATION.md>)을 따른다. `rust-anything gate`는 생성 메타파일이 없어 종료 2이며 통과하지 않았다.
