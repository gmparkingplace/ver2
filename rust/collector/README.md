# 단일 종목 Yahoo 수집기

원본 `scripts/serve_dashboard.py`의 Yahoo `lookup`·`intraday` → `_fresh` → `_with_meta`와 공유 캐시 경로를 조립한 순수 Rust 라이브러리다. 독립 `[workspace]`이며 루트 실행기·설치본에 연결하지 않았다. 기존 원본과 다른 crate는 수정하지 않는다.

## 공개 API

```rust
Collector::new(
    client: Arc<dyn YahooClient>,
    clock: Arc<dyn Clock>,
    calendar: Arc<dyn Calendar>,
    store: Option<Arc<dyn Store>>,
) -> Collector
Collector::lookup(&self, symbol: &str, timeframe: Period, options: Options)
    -> Result<serde_json::Value>
response_json(&Value) -> serde_json::Result<String>
snapshot_key(symbol: &str, timeframe: Period) -> String
```

- `Period`: `D/W/M/M5/M15/M30/H1/H2/H4`. 원본 `/api/lookup`은 D 묶음 안에 `weekly`·`monthly`를 함께 반환하므로 D/W/M은 같은 D 수집 경로다. 특정 하위 프레임만 반환하는 새 형태를 만들지 않았다.
- `Options`: 기존 `chart_market_cache::LookupOptions` 재노출. `force`·`background`·`prefer_stale`·우선순위·소유자·캐시 판별 경계를 보존한다.
- `YahooClient::history`: 정규화 종목과 주기를 받아 저장 Yahoo chart 원문 바이트 또는 `Error`를 반환한다. 네트워크 클라이언트를 자동 생성하지 않는다. `history` 계층의 빈 결과·원문 해석 실패는 호출자가 yfinance에 대응하는 반환/오류로 전달한다. 원문 파싱은 기존 `parse_chart`가 담당한다.
- `Clock::now`: 모든 조회 시작·수집 완료·판정 시각을 주입한다. `Fn() -> DateTime<Utc>`도 사용할 수 있다.
- `Calendar::dependencies`: 기존 `market-response::Deps` 경계를 주입한다. 기본 `ExchangeCalendar`는 실제 Rust 달력·판정·일봉 기준을 사용한다. `trim_first_session`·`annotate`도 교체할 수 있다.
- `Store::lookup`: 저장·작업 대기열 주입. `MarketCache`가 직접 구현한다. 호출자가 명시한 경로로 만든 저장소만 받으며 홈·설정·운영 DB를 찾지 않는다. `None`이면 원본 비공유 5초 캐시를 사용한다.
- `Error`: 원본 예외 이름·메시지·공급처 상태·마지막 성공 시각. `to_json()`은 검증용 오류 표현이다.

## 조립 계약

`candles/lines/marks/state/fib/levels`는 기존 `yahoo-fetch::indicator_frame`을 사용하고 원본 `frame` 반환 순서로 배치한다. 숫자 값과 중첩 객체는 고치지 않는다. 원본 순서대로 종목 이름·생방송 표식·전략·빈 거래 원장·주봉·조회 시각·품질 경고·월봉을 붙인다. 주봉 `_fresh`, 월봉 `_fresh`, 일봉 `_fresh`, 일봉 기준 메타, TTL 메타를 합친 `_with_meta` 순서다. 공유 캐시는 그 결과를 저장한 뒤 마지막 `_with_meta`에서 응답 시점 장 상태를 다시 판정한다.

일봉 강제 갱신은 5초 내부 캐시를 무시한다. 분봉은 원본처럼 `force`가 내부 5초 캐시를 무시하지 않는다. 공유 TTL은 일반 30초·강제 10초이며 미래 `fetchedAt`는 재사용하지 않는다. `prefer_stale`·`background`와 지연 수집은 기존 Rust 공유 캐시·대기열을 그대로 호출한다. 스냅샷 개정·식별자·최근 개정 10개·주월봉 개정 전달도 기존 구현을 호출한다.

숫자 표기와 키 순서가 필요한 응답은 반드시 `response_json`을 사용한다. 일반 `serde_json::to_string`은 Python의 `0.0`, 지수 표기, 구분 공백과 같은 출력 계약을 보장하지 않는다.

## 검증 실행

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo build --manifest-path rust/collector/Cargo.toml --offline --locked
.venv/bin/python -I -B rust/collector/verification/verify.py
cargo fmt --manifest-path rust/collector/Cargo.toml --package chart-collector --check
cargo clippy --manifest-path rust/collector/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path rust/collector/Cargo.toml --offline --locked
```

검증은 저장된 실제 Yahoo 원문 11건을 재사용하며 공급처에 요청하지 않는다. Python은 원본 AST 함수 본문을 그대로 실행하되 `yf.Ticker(...).history`를 저장 원문→`yfinance.utils.parse_quotes`로 대체한다. 시계·Toss 미설정·패턴 부착·스크리너 기억만 명시적으로 격리한다. 공급처 오류는 history 경계에 주입한다. 자세한 수치·해시·차이는 `VERIFICATION.md`와 `verification/comparison.json`을 본다.

## 미검증·범위 밖

- 실제 장중 실시간 시세·공급처 HTTP 왕복·제한·재시도 동작. HTTP 404/429/5xx·타임아웃은 저장 원문 재생기의 history 경계 합성 오류다. 실제 yfinance의 서버 응답별 빈 프레임/예외 선택까지 증명하지 않는다.
- 대량 심볼 동시 조회·성능·장기 실행·실제 앱 연결·화면·설치·배포.
- Toss 수집·카탈로그·계정/인증·실시간 스트림. Yahoo 명시 공급처 분기만 구현한다.
- `_market_lookup` 밖의 패턴 부착·스크리너 기억·HTTP 외피(`servedAt`, 요청 상태/헤더·쿼리 해석). 원본 `/api/lookup`·`/api/intraday`를 읽어 인자 전달을 확인했으나 실제 라우트에 연결하지 않았다.
- 실행 중 작업과 경합하는 `prefer_stale`의 실제 시간 경쟁은 기존 캐시 검증에 의존한다. 수집기 검증은 정지한 대기열의 stale 경로와 동기 완료 `background`를 포함한다.
- `rust-anything gate`는 메타파일이 없어 2로 끝난다. 개별 Rust 검사와 원문 대조 성공을 gate 통과나 전체 앱 완료로 부르지 않는다.
