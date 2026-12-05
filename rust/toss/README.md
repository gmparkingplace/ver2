# 토스 시세 수집기

새 독립 `[workspace]` 라이브러리 `chart-toss`다. 기존 앱과 루트 작업공간은 연결하거나 바꾸지 않았다. 제품 경로는 순수 Rust이며 Python은 원본 대조에만 사용한다. **실제 토스 서버·계좌·키는 호출하지 않았다.**

## 안전 경계

- 주소, 인증 헤더 콜백, 시계, 지터, 체크포인트 저장소를 생성자에 명시한다. 기본 토스 주소나 키를 넣지 않으며 환경변수·홈·설정·DB를 찾지 않는다.
- `TossClient::bearer`는 호출자가 주입한 토큰을 `Authorization`에 담는다. 토큰 발급·키 파일 읽기·계좌·주문은 없다.
- `RustHttp::new(true)`, `RustWebSocket::connect(..., true)`는 숫자 루프백 주소만 허용한다. 8734/8735와 리다이렉트는 거절한다. 검증은 운영 주소로 나가지 않는다.
- HTTP는 `ureq`와 `rustls`, WS는 `tungstenite`와 `rustls`다. 시스템 패키지 설치·커밋·배포는 하지 않았다.

## 공개 API

| 모듈 | 접점 |
|---|---|
| `client` | `TossClient::new`, `bearer`, `get`, `get_with_retry`, `diagnostics`, `Clock`, `SystemClock`, `ManualClock`, `RetryPolicy`, `TossError`, `normalize_candles` |
| `transport` | `HttpTransport`, `HttpRequest`, `HttpResponse`, `RustHttp::execute`, `consume_sse`, `reconnect_sse`, `RustWebSocket::connect`, `validate_url` |
| `symbol` | `toss_symbol`, `canonical`, `topic_for` |
| `catalog` | `Catalog::catalog`, `search`, `resolve` |
| `daily` | `CandleStore::daily` |
| `stream` | `TradeConnection`, `TradeHub::subscribe`, `unsubscribe`, `poll`, `last_trade`, `begin_connect`, `attach`, `drive`, `connection_failed`, `close`, `SseDecoder`, `encode_sse` |
| `collection` | `MinuteCollection::minute`, `status`, `needs_audit`, `key`, `CheckpointStore`, `MemoryStore`, `CollectionResult::cache_payload`, `CollectionError::into_job`, `merge_daily` |
| `adapter` | `snapshot_key`, `lane`, `minute_source`, `session_metadata`, `prices`, `payload` |

`get`의 매개변수는 삽입 순서를 보존하는 `&[(String,String)]`다. 원본처럼 `result`를 반환하며 상향 오류 본문을 오류 메시지에 노출하지 않는다. 허용 경로는 차트·시세·공식 종목·시장 달력뿐이다.

```rust
use std::sync::Arc;
use chart_toss::{ManualClock, TossClient};
use chart_toss::transport::RustHttp;

let client = TossClient::new(
    "http://127.0.0.1:12345", // 호출자가 띄운 합성 서버
    Arc::new(RustHttp::new(true)),
    Arc::new(ManualClock::new(100.0, 1796083200.0)),
    TossClient::bearer("synthetic-token".to_owned()),
    Arc::new(|| 0.25),
)?;
# Ok::<(), chart_toss::TossError>(())
```

## 한도와 재시도

원본은 차트 그룹 초당 5회지만 실제 `_pace`는 그룹 `1.1 / limit`와 **전역 0.25초** 중 긴 값을 쓴다. 헤더 잔량 0이면 `X-RateLimit-Reset`·`Retry-After`를 반영한다. 8초를 넘으면 작업자를 재우지 않고 429 분류 오류를 반환한다.

`get`은 원본처럼 내부 재시도 0회다. 공급처 예산은 429의 헤더 또는 지수 백오프와 주입 지터, 인증 60초, 5xx·네트워크 5·10·20·40·60초를 유지한다. 명시적인 `get_with_retry`만 최대 시도·대기 예산 내에서 다시 호출한다. 예산은 이 클라이언트 인스턴스 수명 안에 유지하며 재시작 뒤 공급처 예산 영속화는 아직 없다.

## 실시간 수명

하나의 `TradeHub`를 소유한 작업자가 `begin_connect` → 연결 생성 → `attach` → `drive`를 반복한다. 실패하면 `connection_failed`와 `next_retry_at`을 사용한다. 구독 주제 20개, 구독 큐 32개이며 초과 시 가장 오래된 항목을 버린다. 체결 시각이 과거인 메시지는 무시하며 체결량을 합산하지 않는다. 마지막 체결은 원래 수신시각을 보존한다. 신선도는 수신 후 **15초 미만**, 미래 수신시각은 신선하지 않다.

마지막 구독 해제·`close`·드롭은 상향 소켓을 닫고 구독 승인 상태를 비운다. 백그라운드 스레드가 허브를 영구 소유하지 않는다. 주기 호출과 다시 연결할 작업자의 취소·조인은 호출자 책임이다. SSE는 순차 소비·파싱·이벤트 인코딩과 `reconnect_sse`의 유한 횟수 자동 재연결을 제공한다. 재연결은 1·2·4초부터 최대30초까지 주입시계로 기다리며 취소 상태를 연결·이벤트 경계에서 확인한다. 대기 중 취소를 즉시 깨우거나 멈춘 본문 읽기를 즉시 중단하는 보장은 없다.

## 수집과 정정

- 원본 일봉 `CandleStore`는 최대 네 쪽·800봉을 재수집해 **전체 교체**하고 30초 캐시의 원천 시각을 보존한다.
- `merge_daily(..., false)`는 공유 수집기의 최근 **30봉** 병합 정책이고 `true`는 전체 교체다. 원본 일봉 저장소의 전체 재조회와 구별한다.
- 원본 분봉 수집은 최근 4시간까지 거슬러 겹치는 쪽을 갱신한다. 10분보다 오래된 OHLC 정정은 전체 역산으로 전환한다. 과거 이력은 186일·512쪽·H4 준비 목표260봉으로 제한한다.
- 8쪽마다, 양보 직전, 복구 가능한 공급처 실패 시 체크포인트를 저장한다. 커서 반복·범위 초과·조정 충돌은 체크포인트를 초기화한다. 머리 갱신까지 완료한 자료만 새 캐시에 발행한다.
- `MemoryStore` 외에 명시적으로 전달한 기존 `MarketStore`를 `CheckpointStore`로 사용할 수 있다. 기본 파일·DB 생성 경로는 없다. `CollectionDeferred`는 기존 스케줄러에 넘길 수 있다.
- 기존 캐시의 키·레인·단일 실행 API를 어댑터에서 재사용한다. H4 변환이나 세션 확정을 분봉 수신으로 대신하지 않는다.

## 검증 재현

```sh
CARGO_TARGET_DIR="$PWD/rust/toss/target" cargo build --manifest-path rust/toss/Cargo.toml --bin verify
python3 -B rust/toss/verification/verify.py
CARGO_TARGET_DIR="$PWD/rust/toss/target" cargo test --manifest-path rust/toss/Cargo.toml -- --nocapture
CARGO_TARGET_DIR="$PWD/rust/toss/target" cargo clippy --manifest-path rust/toss/Cargo.toml --all-targets -- -D warnings
```

범위·수치·해시와 미검증은 [검증 보고서](<VERIFICATION.md>)를 따른다. `rust-anything gate`는 메타파일이 없어 종료2이며 통과로 간주하지 않는다.
