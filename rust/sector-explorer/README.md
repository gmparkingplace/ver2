# Rust 섹터 탐색 조회

원본 `/api/sector-explorer/v2/catalog|overview|node`와 `/api/sector-screener` v1의 수집 없는 조회 단위다. HTTP 소켓·사용자 설정·키·설치 경로를 열지 않는다. 변경은 이 디렉터리 안에만 두었다.

- [공개 API와 연결 요청](API.md)
- [원본 두 번 기록·대조·경계·남은 작업](VERIFICATION.md)
- [독립 의존성](Cargo.toml)

```rust
use chart_sector_explorer::{Context, Explorer, MemorySource, Request};

// data는 준비 API와 공유하는 ScreenerData, catalog는 검증된 Catalog다.
// now는 상위에서 고정한 DateTime<Utc>다.
let context = Context::from_calendar(now);
let mut service = Explorer::native(MemorySource { data: &data });
let request = Request::Node { id: "sector-xlk".into(), page: 0 };
let reply = service.reply(&request, &catalog, "yfinance", &context);
// 상위 라우터가 reply.status/body/headers를 그대로 전송한다.
```

## task-74 v1 조회

`v1::catalog(feature_enabled, v2, fallback_bytes)`는 기존 검증된 v2 투영을 재사용하거나 섹터별 복구용 v1 파서를 사용한다. 같은 `SharedExplorer`의 `v1_reply`와 기존 v2 `reply`를 사용해야 원본의 비대기 슬롯·분당 30회 예산이 공유된다. v1은 별도 캐시를 두지 않고, v2의 엄격한 프레임 절단/참여도 격리를 적용하지 않는다. 원본 두 번 39사례의 객체·계산 요청·본문, 처리기 8경로를 대조했다. 실제 HTTP 소켓·자식 3초 강제 종료는 실행하지 않았다. 정확한 서명·명시적 한계는 [API](API.md), 최종 시험은 [검산](VERIFICATION.md)에 있다.

## task-62 공유 서버 접점

서버에는 `SharedExplorer::native(source)` 하나를 보관하고 전체를 `Mutex`로 감싸지 않는다. `source`는 `SharedSource`의 `&self` 메서드를 구현한다. 기존 `MemorySource`는 두 접점을 모두 지원한다. 원본처럼 응답/엔진 적중은 실행 중에도 반환하고, 동일 키를 포함한 동시 미스는 429 `sector-engine-busy`다. 실제 저장 서버 교체 코드는 담당 범위 밖이므로 변경하지 않았다. 정확한 서명과 `SnapshotReader`의 좁은 잠금 운영법은 [API](API.md)에 있다.

한 서비스 인스턴스를 재사용해야 엔진/완료 응답 캐시와 분당 30회 실행 예산을 유지한다. 매 GET마다 새 서비스 인스턴스를 만들지 않는다. `Context`는 매 요청 새로 생성하며 저장 자료 자체의 시각은 고치지 않는다. SQLite는 좁은 `Source` 접점이 있지만 실제 어댑터는 미완료다.

이 단위 합성 검증 통과는 실제 서버·화면·설치·공급처 연결 합격을 뜻하지 않는다.
