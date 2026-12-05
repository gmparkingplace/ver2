# 섹터 탐색 순수 조회 API

상태: 순수 조회 단위 구현·합성 대조 완료, 상위 연결 미완료. 변경 범위는 `rust/sector-explorer/**`뿐이다. HTTP 상위 라우팅·실제 서버 연결·설치 합격은 이 단위의 결과가 아니다.

## task-74 v1 조회 접점

```rust
pub mod v1 {
    pub struct Request { pub sector: Option<String> }
    pub fn parse_query(method: &str, target: &str) -> Result<Option<Request>, Error>;
    pub fn catalog(feature_enabled: bool, v2: Option<&Catalog>, fallback: &[u8])
        -> Result<Vec<Value>, Error>;
    pub fn snapshot<S: Source, E: Engine>(source: &mut S, engine: &mut E,
        sector: Option<&str>, catalog: &[Value], provider: &str, context: &Context)
        -> Result<Value, Error>;
    pub fn reply<S: Source, E: Engine>(source: &mut S, engine: &mut E,
        request: &Request, catalog: &[Value], provider: &str, context: &Context) -> Reply;
    pub fn member_history_limit(count: usize) -> usize;
    pub fn parse_output(raw: &[u8], success: bool, request: &Value)
        -> Result<Value, EngineError>;
    pub const MAX_OUTPUT: usize = 1024 * 1024;
}
SharedExplorer::v1_snapshot(&self, sector: Option<&str>, catalog: &[Value],
    provider: &str, context: &Context) -> Result<Value, Error>
SharedExplorer::v1_reply(&self, request: &v1::Request, catalog: &[Value],
    provider: &str, context: &Context) -> Reply
```

상위는 기능 설정과 기존 `chart_sector_catalog::load` 결과를 명시한다. v2 후보가 없거나 검증 실패면 `v2: None`과 구버전 파일 바이트를 넘긴다. 기능이 켜져 있고 검증된 v2가 있으면 기존 `v1_sectors` 투영을 재사용하고 구버전 바이트는 파싱하지 않는다. 구버전은 잘못된 한 섹터의 그룹/종목만 비우며 다른 섹터를 살린다. 공개 `SECTORS`는 코드 집합에 재사용하지만 원본 v1의 고정 요청 순서와 `XLY` 복구 명칭은 별도로 보존한다.

**서버당 같은 `SharedExplorer` 인스턴스를 양 API에서 사용한다.** 원본 v2가 v1 `_run`을 호출하므로 슬롯·30회/60초는 공유한다. v1은 결과/응답 캐시가 없어 반복 GET도 매번 예산을 쓴다. v2만 적중 시 실행을 생략한다. 양쪽이 별도 `ConcurrentEngine`을 가지면 원본과 다르다. 기존 `SharedSource`, 달력 `Context`, 네이티브 계산기를 재사용하며 저장/달력/계산기를 새로 만들지 않는다.

v1은 v2보다 느슨하다. `lastConfirmedTime`, 미래 `fetchedAt`, 반환 프레임의 미래 봉/표식은 검사·절단하지 않는다. 계산 입력만 확정일까지 자르고 ETF/IWM 64거래일·주식 최대 400봉을 검사한다. 주식 전체 프레임 이력은 그대로 반환한다. 달력 실패에서도 기존 `expectedDate`/프레임을 남긴다. IWM/ETF/모든 주식이 없어도 등록 그룹이 있으면 빈 시계열로 bundle을 실행한다. v2의 전부 빈 표본 생략·과대 참여도만 격리하는 정책을 v1로 옮기지 않는다. v1 HTTP 응답에는 v2의 4MiB 제한이 없고 엔진의 1MiB 출력 제한과 구분한다.

엔진 입력 2MiB와 결과 구조·1MiB 직렬화 한도는 양쪽 공통 경계다. `parse_output`은 외부 실행기 어댑터용 JSONL 원문 한도·단일 행·중복 키·`{ok,value}`를 검사하지만 직접 네이티브 경로에는 자식이 없다. **3초 실제 강제 종료는 구현/검증하지 않았으므로 동등하지 않다.** UTF-16/32 JSON 바이트 자동 감지, `NaN`을 허용하는 구버전 복구 파일의 미사용 확장 필드는 현재 호환 범위 밖이다. 정상 공개 UTF-8 카탈로그와 모든 기록 사례는 일치했다. 상세 근거는 [task-74 검산](VERIFICATION.md#task-74--v1-별도-조회-계약)이다.

## task-62 서버 교체용 공유 접점 (조기 인계)

```rust
pub trait SharedSource: Send + Sync {
    fn rows(&self, codes: &[String], provider: &str, context: &Context)
        -> Result<Vec<serde_json::Value>, String>;
    fn publication_stamp(&self, codes: &[String]) -> Option<serde_json::Value>;
}
pub trait SharedEngine: Send + Sync {
    fn identity(&self) -> serde_json::Value;
    fn preflight(&self, request: &serde_json::Value) -> Result<(), EngineError>;
    fn run(&self, request: &serde_json::Value) -> Result<serde_json::Value, EngineError>;
}
// preflight는 기본 Ok(()). 직접 NativeEngine에는 설치 확인 대상이 없다.
SharedExplorer::native(source: S) -> SharedExplorer<S>
SharedExplorer::new(source: S, engine: E) -> SharedExplorer<S, E>
ConcurrentEngine::new(inner: E) -> ConcurrentEngine<E>
ConcurrentEngine::with_clock(inner: E, clock: C) -> ConcurrentEngine<E, C>
SharedExplorer::reply(&self, request: &Request, catalog: &Catalog,
                      provider: &str, context: &Context) -> Reply
SharedExplorer::overview(&self, catalog: &Catalog, provider: &str,
                         context: &Context) -> Result<Value, Error>
SharedExplorer::node(&self, id: &str, page: usize, catalog: &Catalog,
                     provider: &str, context: &Context) -> Result<Value, Error>
SharedExplorer::clear(&self) -> Result<(), Error>
```

서버에는 `SharedExplorer<Disk>` 하나를 보관하고 전체를 `Mutex`로 감싸지 않는다. `Disk`는 `SharedSource`를 구현해야 한다. `SnapshotReader`가 가변 접근을 요구한다면 **그 필드만** `Mutex<SnapshotReader>`로 감싸 `publication_stamp` 동안만 획득한다. `rows`는 기존 `ScreenerData::frames_saved`와 명시한 같은 경로를 계속 사용한다. 요청별 사본 이후 저장소 잠금을 반환하고 계산·응답 조립 중 보유하지 않는다. 상위 `saved-api`는 이 작업에서 수정하지 않는다.

`SharedExplorer::native`는 비대기 실행 슬롯 하나와 30회/60초 예산을 제공한다. 사용자 계산기라면 `SharedExplorer::new(source, ConcurrentEngine::new(engine))`로 한 번 감싼다. 엔진 성공 LRU와 완료 응답 LRU는 각각 별도 짧은 잠금이다. 기존 `Explorer`의 행 검증·계산 요청 작성·결과 조립·시각 재결합을 그대로 호출하며 복제하지 않는다. 적중은 실행 슬롯/예산에 접근하지 않는다. 같은 키 동시 미스도 합류하지 않으며 429 `sector-engine-busy`다. `Reply.headers`의 `Retry-After: 3`을 전송해야 한다. `clear`는 예산을 초기화하거나 진행 요청을 취소하지 않는다.

원본 순서는 완료 응답 키/stamp → 응답 LRU → 저장 행 읽기 → 엔진 LRU → 입력 2MiB 검사 → 가용성 검사 → 비대기 슬롯 → 예산 → 실행 → 슬롯 반환 → 성공 LRU다. 따라서 busy 요청도 앞단 stamp/저장 **읽기**는 가능하며, 파일·DB 쓰기/생성 없음과 읽기 없음은 다른 주장이다. 직접 함수 실행에는 자식 프로세스의 3초 강제 취소가 없다. task-74에서 결과의 1MiB 직렬화 한도는 추가했지만 실제 stdout 파일과 강제 취소의 동등성은 주장하지 않는다.

## 공개 접점

- 독립 `[workspace]`, 패키지 `chart-sector-explorer`.
- `Explorer<S: Source, E: Engine = BudgetedEngine<NativeEngine>>`: 호출자가 검증한 `Catalog`와 고정 주입한 `Context`로 `catalog`, `overview`, `node`를 조회한다.
- `Source::rows(codes, provider, context)`는 저장 행을 요청 전용 사본으로 반환한다. 공급처 조회·수집·인증·설정 탐색·빈 DB 생성은 금지한다.
- `Source::publication_stamp(codes)`는 관련 메모리 교체 또는 같은/다른 SQLite 연결의 커밋·파일 교체를 감지하는 불투명 식별자다. 원천 `dataRevision`만으로 만들면 안 된다. 읽기 실패 또는 지원 불가이면 `None`을 반환하여 완료 응답 재사용을 끈다. 키 검사와 자료 읽기는 같은 저장 방식을 사용해야 한다.
- `Context`는 호출자가 고정 주입한 현재 UTC 시각, 기대 확정일, 최근 XNYS 64거래일, `checkedAt`을 제외한 장 상태를 담는다. 확인하지 못한 달력·장 상태는 재사용하지 않는다. 달력은 주말 추정으로 대체하지 않는다.
- `NativeEngine`은 `chart_sector_core::run`을 같은 프로세스에서 직접 호출한다. Python·Node·원본 실행기 자식 호출은 제품 경로에 없다. 대조 및 실패 주입을 위한 좁은 `Engine` trait를 제공한다.
- `overview_typed`·`node_typed`와 `payload` 모듈은 구조화된 응답을 제공한다. 원문 전송은 키 순서를 보존하는 `reply`를 쓴다.
- 기존 독립 `Explorer::native`와 `BudgetedEngine`은 그대로 보존한다. 서버의 동시성 계약에는 위 `SharedExplorer::native`를 사용한다. `&mut Explorer` 전체의 `try_lock`은 캐시 적중도 거절하므로 원본과 동등하지 않다. `EngineClock`으로 단조 예산 시계를 주입할 수 있다. 자식의 3초 강제 종료는 같은 프로세스 호출과 동등하지 않으며 취소 정책은 미완료다.
- `Request`는 목록·개요·노드/페이지를 구분한다. 상위 라우터는 `parse_query`로 질의를 검사하고 `Reply`의 상태·본문·`Cache-Control: no-store`를 전송할 수 있다.

## 응답 정책

원본 `/api/sector-explorer/v2/catalog|overview|node`를 따른다. IWM은 비교 기준, 광역 ETF 11개와 ITA는 별도 배열, 등록 소형주 6종은 수동 분류 표본이다. ETF 보유 종목으로 확대하지 않는다. 노드 페이지는 20종목이며 전체 참여도와 `snapshotRevision`은 페이지와 무관하게 전체 등록 종목을 기준으로 한다. 임의 필터·정렬 질의는 원본과 같이 거절한다. 실제 화면의 필터는 클라이언트 책임이다.

ETF/IWM 계산 창은 정확한 64거래일·양수 거래량을 요구한다. 개별 주식은 최대 400봉(등록 수에 따른 2MiB 입력 예산 적용)이며 0거래량을 허용한다. 복기 프레임은 전체 보존 이력을 확정일까지 자르고 날짜 표식·희소 선·위치 배열을 함께 자른다. 누락 위치는 없애지 않는다. 저장 원본은 수정하지 않는다.

개정은 실제 사용 봉·판단 상태·선·마커·가격 기준·정정·계산 버전과 행 상태를 묶는다. 열람/수집 시각·저장 식별자·미래 봉만 바뀐 경우 개정은 유지한다. 관련 원천이 같은 `dataRevision` 문자열로 재발행되어도 완료 응답 키는 무효화해야 한다.

## 비용·캐시 경계

엔진 성공 결과만 32건 재사용한다. 완료 응답은 최대 32건·시각 슬롯을 제외한 조각 합계 16MiB이며 LRU 순서다. 키에는 카탈로그 공개 개정과 내용 digest, 요청·공급처·기준일·거래일·장 상태·엔진 식별자·저장 stamp가 들어간다. 조립 전후 stamp가 달라지면 저장하지 않는다. 부분·오류·미래 원천·불명 달력·일부 페이지는 완료 응답에 저장하지 않는다. 과거 방향 시간 이동은 재검사한다.

`clock_parts`는 최상위 `checkedAt`, ETF 복기와 종목 프레임 `marketSession.checkedAt`만 분리한다. 저장 `fetchedAt`·정정 이력·그 밖의 동명 문자열은 그대로 둔다. 슬롯 불일치면 응답 재사용만 포기한다. 실제 재결합 본문이 정확히 4MiB이면 허용하고 1바이트 초과하면 503 `response-too-large`다. 길이가 늘어난 소수초 시각도 매번 다시 검사한다.

## 다른 담당에게 필요한 접점

`screener-data`의 공개 API가 준비되어 `MemorySource { data: &ScreenerData }`를 직접 연결했다. `frames_memory`와 `publication_stamp`를 재사용하며 확정/저장 구현을 복제하지 않는다. `Context::from_calendar(now)`는 `market-calendar`의 `expected_date`·`sector_sessions`·`market_session`을 직접 호출한다. 두 어댑터의 합성 메모리 준비→조회→동일개정 정정→미래 원천 보류/해제와 개장·마감+30분 경계 시험을 추가했다. 이 연결은 실제 HTTP 준비 POST나 DB 경로의 합격이 아니다. `market-store` 담당: 읽기 전용 조회와 own/external WAL commit·교체 감지 식별자를 이용하되 이 단위가 DB 구현을 복제하지 않는다.

상위 라우터: 405/414/400/404와 429 `Retry-After: 3`, 카탈로그 검증 503의 처리를 연결해야 한다. 목록은 저장소나 공급처 선택을 호출하지 않아야 한다. 실제 사용자 DB·키·설정·상주 포트·외부망은 검산에서 사용하지 않는다.

## 검산 범위

원본 고정 합성 표본을 빈 임시 CWD/HOME에서 소스 사본만으로 두 번 실행하고 원문과 입력·소스 해시를 남긴 뒤 Rust 대조를 마쳤다. 달력과 저장 행은 합성으로 고정 주입한 경계 표본이며 실제 XNYS 달력·원본 `screener_data.frames`를 실행한 통합 시험이 아니다. 100봉/64창의 날짜는 주중 합성 레이블이므로 실제 휴장 검증 근거로 사용하면 안 된다. 실제 앱 HTTP/화면/준비 POST·공급처·설치는 아직 연결하지 않았다. 순수 GET 의도의 누락·부분·오류·정정·같은 개정 재발행·11개 완결·노드·페이지·질의 거절·재사용을 별도로 검증한다. 최종 수치와 남은 경로는 `VERIFICATION.md`에 기록한다.
