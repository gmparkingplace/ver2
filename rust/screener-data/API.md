# 저장 일봉 스크리너 API

이 단위는 독립 `[workspace]`인 `chart-screener-data` 라이브러리다. 제품은 Python·Node·공급처·설정 파일을 호출하지 않는다. 상위 Route에서 `chart-screener-data = { path = "../screener-data" }`로 연결한다. 루트 작업공간에 편입하지 않는다.

## 호출 순서

1. 상위 서버가 루프백·Host·Origin·세션·승인을 검증한다.
2. GET은 `codes_from_query(query)`로 코드를 검증하고 `ScreenerData::frames_memory` 또는 `frames_saved`를 호출한다. 공급처와 저장 방식은 상위가 명시한다.
3. POST는 상위 서버가 헤더·길이·중복 JSON 키·단일 symbol을 검증한 뒤 `symbol(&value)`로 정규화한다. `prepare_one(code, provider, explicit, clock, collect)`에 단일 수집 콜백을 주입한다.
4. 응답은 `chart_json_compat::dumps(..., Layout::Body)`로 직렬화한다. 요청 오류는 `RequestError { status, reason }`이며 `body()`가 기존 `error`·`kind`를 반환한다. 429에는 상위가 `Retry-After: 3`, 모든 응답에 `Cache-Control: no-store`를 붙인다.

## 공개 형식

```rust
pub fn symbol(value: &serde_json::Value) -> Result<String, RequestError>;
pub fn codes_from_query(query: &str) -> Result<Vec<String>, RequestError>;
pub fn aware(value: &serde_json::Value) -> Result<chrono::DateTime<chrono::Utc>, DataError>;
pub fn row(code: &str, payload: Option<&serde_json::Value>, now: DateTime<Utc>)
    -> Result<serde_json::Value, DataError>;

pub trait Clock {
    fn now(&self) -> DateTime<Utc>;
    fn monotonic(&self) -> f64;
}
pub enum SavedSource<'a> {
    Disk(&'a std::path::Path),
    Opened(&'a chart_market_store::MarketStore),
}
impl ScreenerData {
    pub fn new() -> Self;
    pub fn remember(&self, payload: &Value) -> Result<(), DataError>;
    pub fn publication_stamp(&self, codes: &[String]) -> Result<Vec<Option<u64>>, DataError>;
    pub fn frames_memory(&self, codes: &[String], provider: &str, now: DateTime<Utc>) -> Value;
    pub fn frames_saved(&self, codes: &[String], provider: &str, now: DateTime<Utc>, source: SavedSource<'_>) -> Value;
    pub fn prepare_one<C: Clock, F, E>(&self, code: &str, provider: &str, explicit: bool,
        clock: &C, collect: F) -> Result<Value, RequestError>
        where F: FnOnce(&str) -> Result<Value, E>;
}
```

`row`는 입력 코드가 이미 정규화됐다고 가정한다. `frames_*`도 원본처럼 코드 검증을 반복하지 않으므로 외부 입력은 반드시 `codes_from_query`를 거친다. 오류가 난 행만 `cache-error/saved-frame-unreadable`로 격리한다. 미지원 공급처는 저장소를 열지 않는다.

`prepare_one`은 `explicit=false`이면 콜백을 호출하지 않고 403을 반환한다. 이 인자는 명시적 단일 수집 의도를 전달할 뿐 사용자 인증·승인을 대체하지 않는다. 상위 서버가 인증을 마친 콜백만 넘겨야 한다. 전역 단일 준비 잠금은 **동일한 ScreenerData 인스턴스** 안에서 적용되므로 앱 전체가 인스턴스 하나를 공유한다. 콜백 오류 원문은 503 `prepare-unavailable`로 가린다. 시계는 요청 시작의 단조 시각과 수집 완료 뒤의 UTC 시각을 제공한다.

## 저장과 개정

- 메모리는 Yahoo D/생략 D, 비어 있지 않은 candles만 복사하며 최대 64개다. 읽기는 최근 사용 순서를 바꾸지 않고 `remember` 발행만 마지막으로 이동한다.
- 같은 `dataRevision`으로 정정해도 새로운 발행 번호가 생긴다. 반환값은 복사되므로 호출자의 수정은 저장 자료를 바꾸지 않는다.
- 디스크는 `chart_market_store::read_snapshot`의 현재 계산 버전 키만 읽는다. 없는 DB를 만들지 않고 스키마를 이관하지 않는다. 이미 열린 저장소는 `get(snapshot_key(...))`로 읽는다.
- 저장 자료 전체의 일관된 트랜잭션이나 완성 응답 캐시는 제공하지 않는다. 상위 응답 캐시는 시작/끝 발행 번호 또는 저장소 stamp를 비교하고 바뀐 응답을 캐시하지 않아야 한다.

## 달력 연결과 순서

`expected_date`·`market_session`·`confirmation_at`·`judgment_metadata`는 `chart-market-calendar`의 실제 API를 직접 쓴다. 잘못된 마지막 candle/time은 원본의 바깥 예외 경계를 이 단위가 보완한다. 지원 날짜 범위 밖은 휴장일 추정 없이 보류한다.

일반 `row`는 입력 프레임의 허용 필드를 **입력 삽입순서**로 보존한다. 원본 `remember`는 `frozenset(FRAME_FIELDS)`를 순회하므로 프로세스의 `PYTHONHASHSEED`에 따라 키 순서가 바뀐다. 합성 기준은 `PYTHONHASHSEED=0`을 고정하고 메모리 프레임만 그 순서를 재현한다. 원본의 해시 시드 간 바이트 안정성을 주장하지 않는다. 배열 순서·필드 값·오류 원문은 정규화하지 않는다.

구현과 검증 결과는 [README](README.md)에 기록했다. `frames_with`는 기존 읽기 전용 저장소 어댑터를 주입할 때 쓰며 원본처럼 행마다 독립적으로 호출한다. 공유 저장소 stamp는 `chart_market_store::SnapshotReader::snapshot_stamp` 또는 `MarketStore::publication_stamp`를 재사용한다. HTTP 핸들러·세션·승인·실제 공급처·설치·상주 서버는 이 단위 밖이다.
