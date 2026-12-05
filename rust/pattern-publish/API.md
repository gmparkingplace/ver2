# 네 계열 게시 API

상태: 수평선 게시는 기존 원본 75건 계약을 그대로 유지한다. 새 단일 게시 경로는 `flag`·`triangle`·`structure`를 주입 엔진으로 처리할 수 있게 확장했지만, 세 Rust 엔진은 아직 이 크레이트에 연결되지 않았다. HTTP·공급처·작업 큐 연동은 상위 범위다. 패키지는 `chart-pattern-publish`, 라이브러리는 `chart_pattern_publish`다. 자체 `[workspace]`를 사용한다.

## 기존 수평선 API (유지)

```rust
use chart_pattern_publish::{HorizontalPublisher, Prepared};
let publisher = HorizontalPublisher::new(store.clone()); // Arc<MarketStore>
let result = publisher.evaluate(&payload, now)?;
// 작업 큐에서는 두 단계를 나눌 수 있다.
let prepared: Prepared = publisher.prepare(&payload, now)?;
let result = publisher.publish(prepared)?;
```

- `new`는 수평선 전용이다. 기존 `evaluate`·`prepare`·`evaluate_with_levels`·`prepare_with_levels`·`publish`·`attach`의 시그니처와 반환 계약은 바뀌지 않았다.
- 입력 `payload: &serde_json::Value`와 `now: chrono::DateTime<Utc>`는 호출자가 주입한다. 공급처·수집·설정 파일·운영 경로·현재 시각을 찾지 않는다.
- `prepare`가 공개 `pattern-api` 설정·키 도우미와 `chart-pattern-engine::analyze_json`을 직접 사용한다. 엔진 계산 중 저장소 잠금을 잡지 않는다.
- `publish`는 준비 시점의 이전 개정과 현재 개정, 수집 시각을 SQLite 트랜잭션 안에서 재대조한다. 같은 개정의 더 새 수집 시각도 보호한다.
- `evaluate`는 `prepare` 후 `publish`다. 동일 계산 입력의 최근 8개 결과는 게시자별로 재사용하며 응답 시각·최근 사건·표시 창만 다시 적용한다.
- 반환은 원본 `pattern_service.evaluate(..., family='horizontal')`의 투영된 객체다. 저장 결과에는 전체 이력·`barHashes`·`trackedEvents`가 남고 반환에서는 공개 `window::project`를 적용한다.
- `attach(&payload, now, enabled, shared_cache)`는 수평선 필드만 연결한다. `enabled=false`이면 입력을 그대로 반환하고 계산·읽기·쓰기를 하지 않는다. `shared_cache=false`이면 `patternAnalysis`에 `shared-cache-disabled`를 붙인다.
- 세션 불명·낡은 입력 등 원본의 비적격 입력은 계산은 하되 저장하지 않고 `paused`로 반환한다. 비활성 상태와 다르다.
- `evaluate_with_levels(&payload, now, Option<&Value>)`와 `prepare_with_levels(...)`는 비동기 제출 시 고정한 설정을 받는다. `None`이면 저장 설정을 읽고 `Some`이면 원본 `levels_override`처럼 우선한다. 설정을 저장하거나 다른 설정 키를 덮지 않는다.
- `Prepared`는 원 저장소 `Arc`에 묶인다. 다른 저장소의 게시자로 넘기면 `prepared-store-mismatch`를 반환한다. 저장소당 게시자 하나를 공유해야 계산 재사용도 공유된다.
- `evaluate`·`prepare`·`publish`의 오류는 `Result<_, Error>`다. `attach`는 계산 오류를 원본처럼 `patternAnalysis`의 `invalid-data`·`storage-error`·`calculation-error`로 바꾸고 원래 봉을 보존한다. HTTP 봉투와 작업·공급처 연동은 상위가 소유한다.
- 경합에서 게시를 거절해도 반환 `sourceStatus`는 원본처럼 준비 때의 `ready`일 수 있다. 이때 반환 `events`에는 `basisSnapshotId`가 없을 수 있고 `recentEvents`는 실제 저장 사건이다. 응답을 곧 저장 완료의 증거로 해석하면 안 된다.
- 시간은 주입한 UTC 시각을 Python `datetime.isoformat()`과 같은 초/6자리 마이크로초 표기로 쓴다. 나노초는 원본 표현 정밀도 밖이다.

## 네 계열 단일 게시 경로

```rust
use chart_pattern_engine::JsonParams;
use chart_pattern_api::Features;
use chart_pattern_publish::{
    AnalyzeFamily, Family, FamilyEngines, PatternPublisher, Prepared,
};

pub type AnalyzeFamily =
    for<'a, 'b> fn(&'a Value, JsonParams<'b>) -> std::result::Result<Value, String>;

let publisher = PatternPublisher::with_engines(
    store.clone(),
    FamilyEngines::new(
        chart_flag_patterns::analyze,
        chart_triangle_patterns::analyze,
        chart_structure_patterns::analyze,
    ),
);

let result = publisher.evaluate_family(Family::Flag, &payload, now)?;
let prepared: Prepared = publisher.prepare_family(Family::Triangle, &payload, now)?;
let result = publisher.publish(prepared)?;
let attached = publisher.attach_features(
    &payload,
    now,
    Features::parse("horizontal,flag,triangle,structure").ok_or(())?,
    true,
)?;
```

- `AnalyzeFamily`는 세 새 순수 엔진의 공개 서명 `pub fn analyze(candles: &Value, params: JsonParams<'_>) -> Result<Value, String>`을 그대로 받는다. 이 크레이트는 그 파일·락을 직접 의존하지 않는다.
- `FamilyEngines`는 세 함수 포인터를 **필수**로 받는다. 기본값·가짜 성공·다른 엔진 위임은 없다. 주입하지 않은 계열을 계산하면 `Error::Unavailable`이며, `attach_features`에서는 `engine-unavailable`이 된다.
- `Family::Horizontal`은 항상 내장 `analyze_json`을 쓴다. 주입 엔진으로 수평선을 대체할 수 없다.
- `evaluate_family(family, payload, now)` / `evaluate_family_with_levels(...)` / `prepare_family(...)` / `prepare_family_with_levels(...)`는 `evaluate`/`prepare`와 같은 준비·게시·재사용 경로를 쓴다. `Prepared::family()`가 계열을 돌려준다.
- `attach_features(payload, now, features, shared_cache)`는 `chart_pattern_api::Features`의 네 비트를 `horizontal`→`patternAnalysis`, `flag`→`flagAnalysis`, `triangle`→`triangleAnalysis`, `structure`→`structureAnalysis` 순서로 붙인다. 켜지지 않은 필드는 만들지 않는다.
- `features.any() == false`이면 입력을 그대로 반환한다. `shared_cache == false`이면 켜진 각 계열에 `{"enabled":false,"sourceStatus":"shared-cache-disabled"}`를 붙이고 저장소를 읽거나 쓰지 않는다.
- 지원하지 않는 종목·주기는 `{"enabled":true,"timeframe":tf,"sourceStatus":"unsupported"}`를 붙인다. `attach`의 기존 수평선 분기와 같은 모양이며 `symbol`은 넣지 않는다.
- 계산 오류는 원본 `analysis_failure`처럼 `invalid-data`(세 안정 문구)·`storage-error`(SQLite)·`calculation-error`로 분류한다. 주입 엔진 오류 문자열이 `invalid-bar-order`·`invalid-ohlcv`·`invalid-confirmed-cutoff`이면 `invalid-data`다. 미주입은 `engine-unavailable`이다. `tf != "D"`이면 오류 객체에 `timeframe`을 더한다.
- `attach_features`는 계열별 오류를 붙이고 나머지 계열을 계속 처리한다. `symbol` 누락 같은 호출 오류는 원본처럼 바깥으로 낸다.

## 원본 prepare·권한과의 대응

`scripts/pattern_service.py`에는 `prepare` 함수가 없다. 비동기 경로의 `pattern_async._context`가 제출 시 기능 목록·공유 캐시·저장소·수평 설정을 고정하고, `_attach_frozen`이 계열별 `pattern_service.evaluate`를 호출한다. Rust의 `prepare_family`/`publish`는 계산과 게시를 나누는 같은 두 단계 접점이고, 비동기처럼 설정을 고정하려면 `prepare_family_with_levels`/`evaluate_family_with_levels`에 고정 `levels`를 넘긴다. `attach_features`는 현재 저장 설정을 읽는 동기 attach이며 고정 levels 인자를 받지 않는다.

HTTP 권한(같은 출처·세션 토큰·기능 비활성 503)과 opt-in 설정 파일·환경 변수는 이 크레이트가 소유하지 않는다. 호출자가 이미 검증한 `Features`와 `shared_cache`를 넘기며, `supported`의 종목·주기 제한만 `chart-pattern-api`를 통해 적용한다. 이 경계는 기존 `attach`와 같다.

## 계열별 원본 차이

| 항목 | horizontal | flag / triangle / structure |
|---|---|---|
| 지원 | 주식·코인 아님, `^` 불가, D·분봉 | 주식·코인, `^` 불가, D·분봉 |
| 분봉 연속성 | 비코인은 `missingBarsBefore` 필요 | 같음(코인은 불필요) |
| 설정 | `pattern-levels`를 읽고 키에 설정 해시 포함 | 설정을 읽지 않고 `levels={}`, 키에 설정 해시 없음 |
| `levels_override` | 적용 | 무시 |
| 규칙 버전 | `horizontal-{tf}-v1` | `{family}-{tf}-v2`, H4만 `v3` |
| 저장 키 | `horizontal|symbol|tf|rule|configHash` | `{family}|symbol|tf|rule` |
| 재조정 웜업 | 21 | flag 17/54, triangle 14/74, structure 18/60 (`same_start` 여부) |
| 사건·근거·추적·트랜잭션 | 공통 | 공통 |

`attach`는 수평선만 붙이는 옛 계약이고, `attach_features`는 네 계열을 붙이는 새 접점이다. 두 함수 모두 원래 차트의 봉·필드를 보존한다. 원본의 `structureEvidenceV2`는 `Features` 네 비트 밖의 별도 병행 엔진이므로 이 접점에 포함하지 않는다.

## 검산 상태

- 기존 수평선 원본 75건: 옛 API와 새 `Family::Horizontal` 경로에서 각각 같은 반환 JSON·다섯 표 JSON TEXT를 재현했다. 기준선 파일은 원본을 임시 경로에 두 번 다시 실행해 같은 SHA-256임을 확인했고 덮어쓰지 않았다.
- 새 가족 원본 기록: 51건을 실제 원본으로 두 번 실행해 동일함을 확인했다. 이 중 수평선·설정 행·미지원·공유 캐시 비활성 경로 16건은 실제 Rust 수평선 엔진 또는 엔진 없는 지원/비활성 분기로 반환·표를 재생했다.
- `flag`·`triangle`·`structure`의 **실제 Rust 계산**은 세 엔진이 아직 연결되지 않아 검증하지 않았다. 가족 기록은 그 엔진들이 들어올 때 대조할 기준선이다. 대체 함수 포인터 시험은 게시·조정·재사용 배관만 확인하며 계산 동등성의 증거가 아니다.

원본에는 `pattern_service.publish` 함수가 없다. 실제 연결은 `pattern_service.evaluate` 내부 조정 → `MarketStore.pattern_publish`다. Rust도 저장 중복·원자성 구현을 복제하지 않고 `chart_market_store::pattern_publish`를 사용한다.

[검증 기록](<verification/VERIFICATION.md>) · [README](<README.md>) · [현재 상태](<STATUS.md>)
