# 실시간 표시 서버 라우트

순수 Rust의 독립 `[workspace]` 라이브러리다. 앱 연결·설치·배포는 하지 않는다. 실제 공급처·인증·개인 설정·DB를 자동 탐색하지 않는다.

## 공개 API

- `RealtimeRoutes::new(Arc<dyn Sources>, Arc<dyn Clock>, server_header)`: 공급처와 시계를 명시한다. 버전 헤더는 호출자가 지정한다.
- `RealtimeRoutes::prepare(&Request, port) -> Option<RouteReply>`: 세 GET 경로를 처리한다. 전역 루프백·Host·Origin·Referer 검사 → SSE 활성 여부 → 추가 Origin 검사 → 코드 정규화/구독 순서를 유지한다.
- `RouteReply::Response(Response)`: 상태선·헤더 순서·본문 바이트를 포함한다. `Response::to_bytes()`로 전송한다.
- `RouteReply::Stream(StreamSession)`: 아직 스냅샷을 조회하지 않은 열린 구독이다. `StreamSession::write_to(&mut dyn Write)`가 헤더 → REST 스냅샷 → 구독 이벤트/심장박동을 즉시 전송한다. 호출자는 소켓 쓰기 제한을 `WRITE_TIMEOUT`(15초)으로 설정한다.
- `impl ServiceRoutes for RealtimeRoutes`: `/api/market-context`, `/api/intraday-status`를 기존 `ApiBytes`로 제공한다. SSE는 이 어댑터가 아니라 `prepare`로 연결한다.
- `Sources`: `enabled`, `subscribe`, `snapshot`, `market_context`, `minute_progress`를 주입한다. `minute_progress`는 기존 수집기 상태만 읽고, 없거나 Yahoo 경로이면 `None`을 반환해야 한다. 생성·수집을 시작하면 안 된다.
- `Subscription::next(Duration)`: 이벤트는 `Some`, 5초 무수신은 `None`, 소켓/취소 종료는 `io::Error`다. `close`는 라우트가 한 번 호출하며 구현 자체도 반복 호출에 안전하게 만드는 것을 권한다.
- `Clock`: HTTP 날짜용 초와 `servedAt`용 UTC 원문을 주입한다.
- `MarketContextInput`: Yahoo 종가·기준일·조회 시각·실패 여부다. 계산은 `chart_yahoo_fetch::market_context`를 직접 재사용한다. 분봉 기본 응답도 `chart_yahoo_fetch::intraday_status`를 재사용한다.
- `RouteError`: 원본 예외의 메시지·코드·상태·재시도·마지막 성공 시각을 전달한다.
- `HubSubscription::subscribe(Arc<Mutex<chart_toss::stream::TradeHub>>, code)`: 기존 허브를 재사용하는 얇은 대기·해제 어댑터다. 상향 연결·허브 구동·재접속은 기존 `rust/toss` 소유이며 여기서는 중복 구현하지 않는다. 기존 `RustHttp::consume_sse`도 다시 구현하지 않는다.

## 리드 연결 시 주의

기존 `ServiceReply`에는 무한 스트림과 임의 `Retry-After` 헤더 표현이 없다. 다른 crate 변경이 금지되어 이 제한을 바꾸지 않았다. **세 라우트의 전체 계약은 `prepare`로 연결**해야 한다. JSON 기본 성공/일반 오류는 `ServiceRoutes::response`로도 붙일 수 있지만, 이 어댑터만 사용하면 `Retry-After`는 전달할 수 없다. 이 제한을 완전 연결이라고 주장하지 않는다.

```rust,ignore
match realtime.prepare(&request, port) {
    Some(RouteReply::Response(reply)) => socket.write_all(&reply.to_bytes())?,
    Some(RouteReply::Stream(session)) => {
        socket.set_write_timeout(Some(WRITE_TIMEOUT))?;
        session.write_to(&mut socket)?;
    }
    None => { /* 다른 ServiceRoutes로 전달 */ }
}
```

## SSE 바이트 계약

원본에는 이름 있는 `event:`·`id:`·`retry:`가 **없다**. 이를 추가하지 않는다. 모든 이벤트는 `data: ` + Python 공백/숫자 표기 JSON + `\n\n`이며, 무수신은 `: heartbeat\n\n`다. REST는 `kind: quote`, `source: toss-rest`이고 새 체결로 재분류하지 않는다. 스냅샷의 제어된 오류는 `quote-unavailable`이며 이후 구독은 계속된다. 구독 이벤트 필드와 순서는 그대로 보존한다. 재접속 상태는 허브의 자료를 전달할 뿐 라우트에서 만들지 않는다.

원본 서버에는 15초 신선도 필터나 15초 구독 TTL이 없다. 15초는 소켓 쓰기 제한이며, 화면 신선도는 체결 `timestamp` 나이 `< 15000`·캐시 아님·승인/화면 상태의 조합이다. 오래된 체결도 삭제하거나 새 시각을 찍지 않고 그대로 전송한다. 마지막 연결 종료/쓰기 오류/취소/세션 드롭은 구독을 해제한다. 브라우저의 자동 재연결 간격은 원본처럼 `EventSource` 기본 동작의 책임이다.

## 재현

```sh
PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -B rust/realtime/verification/record_original.py a
PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -B rust/realtime/verification/record_original.py b
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --manifest-path rust/realtime/Cargo.toml --offline --locked -- --nocapture
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --manifest-path rust/realtime/Cargo.toml --offline --locked --all-targets --no-deps -- -D warnings
```

초기 잠금 파일 생성만 `cargo check --offline`으로 수행했다. 새 내려받기는 없고 이후 명령은 잠금 파일을 고정한다. 검증 기록과 치환 목록은 [VERIFICATION](<VERIFICATION.md>), 전체 지문은 [SHA256SUMS](<verification/SHA256SUMS>)에 있다.

## 미검증

실제 토스·키·계좌·실제 시장 장중 자료·실제 Yahoo 조회, 브라우저 소비 화면·`rust/ui` 연결, 상위 앱 연결, 성능·장시간 동시성·실제 5초/15초 대기·TLS/프록시는 미검증이다. 원본의 동적 오형식 자료 전체와 비유한 JSON은 전수 이식 범위가 아니다. `rust-anything gate`는 메타파일 부재로 종료2이며 통과가 아니다.
