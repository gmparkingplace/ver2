# 일봉 가격 기준·신선도 프레임 API

`chart-frame-meta`는 `scripts/time_contract.py`의 `daily_basis_meta`, 관련 `_basis_*`, `_fresh`를 제품 Rust로 옮긴 독립 `[workspace]` 라이브러리다. 이 폴더 밖의 원본·루트 Cargo·다른 담당 코드는 수정하지 않았다. 상위는 `chart-frame-meta = { path = "../frame-meta" }`로 연결하고, 루트 작업공간에는 편입하지 않는다.

## 1. 공개 API

```rust
pub const BASIS_META_VERSION: i64 = 1;
pub const BASIS_FACTOR_TOLERANCE: f64 = 1e-9;

pub fn daily_basis_meta(
    code: &str,
    tz: &str,
    candles: Option<&serde_json::Value>,
    factors: Option<&serde_json::Value>,
    actions: Option<&serde_json::Value>,
    session: Option<&serde_json::Value>,
    source: Option<&str>,
) -> serde_json::Value;

pub fn fresh(
    out: &serde_json::Map<String, serde_json::Value>,
    code: &str,
    tz: &str,
    last_t: &serde_json::Value,
    tf: &str,
    cache: &serde_json::Map<String, serde_json::Value>,
    now: chrono::DateTime<chrono::Utc>,
) -> serde_json::Value;
```

`serde_json`의 `preserve_order`·`arbitrary_precision` 기능을 사용한다. 출력 `Map`은 삽입 순서를 유지하므로 상위의 정규 직렬화기로 그대로 내보내면 원본 키 순서가 보존된다.

호출 예:

```rust
use chart_frame_meta::{daily_basis_meta, fresh};
use serde_json::{Map, Value};

let source = payload.get("source").and_then(Value::as_str);
// factors·actions는 상위가 일봉 열/기업행동을 JSON 값으로 변환해 넘긴다.
let factors: Option<&Value> = None;
let actions: Option<&Value> = None;
let meta = daily_basis_meta(
    &code, &tz,
    payload.get("candles"),
    factors,
    actions,
    payload.get("marketSession"),
    source,
);

let last = payload.get("candles")
    .and_then(Value::as_array)
    .and_then(|candles| candles.last())
    .and_then(|candle| candle.get("time"))
    .unwrap_or(&Value::Null);
let frame = payload.as_object().ok_or("frame-must-be-object")?;
let refreshed = fresh(frame, &code, &tz, last, "D", &Map::new(), now);
```

## 2. `daily_basis_meta`

원본과 같이 **순수 함수**다. 시계·달력·파일·환경 변수·네트워크를 읽지 않는다. 모든 JSON 입력 형태에 대해 값을 추정하지 않고 `None`/`false`와 이유 문자열을 돌려준다.

### 2.1 인자

| 인자 | 의미 |
|---|---|
| `code` | 종목 코드. `chart_market_calendar::market_of`와 같은 접미사 규칙(`-USD`, `.KS`/`.KQ`, `^KS11`/`^KQ11`)으로 통화 시장을 정한다. |
| `tz` | `Asia/Seoul`, `America/New_York` 등 시간대 문자열. 세션 사본의 `tz`와 통화 판정에만 쓴다. |
| `candles` | `[{"time": ...}, ...]` 모양의 일봉 배열. 생략과 `null`은 빈 배열과 같다. 마지막·직전 원소가 객체일 때만 `time`을 읽는다. |
| `factors` | 마지막 봉의 조정계수. `null`/생략/bool은 미상, 수는 그 값, 배열은 마지막 원소를 쓴다. 마지막 원소가 수·bool·문자열이면 `float()` 상당 변환을 하고, 그 밖은 미상이다. |
| `actions` | `(날짜, 종류)` 쌍의 배열. 원소는 길이 2 배열·2문자 문자열·키 2개 객체로 풀린다(원본의 튜플 풀기와 같다). 그 밖의 원소는 건너뛴다. |
| `session` | 이미 계산된 세션 객체. 생략·`null`·비객체는 `state="unknown"` 사본이 된다. 달력을 다시 조회하지 않는다. |
| `source` | `Some("yfinance")`/`Some("yahoo")`만 `adj_close`와 검증 후보가 된다. `Some("toss")`는 명시적 미지원, 그 밖/`None`은 `unknown` 방법과 `adjustment-unverified`다. |

`factors`의 수용 형태는 원본의 덕타이핑을 따른다. 최상위 문자열은 마지막 문자, 최상위 객체는 마지막 키를 수로 읽는다(예: `"1.5"` → `5.0`, `{"1": 0}` → `1.0`). ASCII 부호·소수·지수·밑줄·`inf`/`nan` 표기를 지원하며, 유니코드 숫자처럼 CPython `float()`만 받는 문법 전체를 주장하지는 않는다.

### 2.2 출력

키 순서는 원본 dict 삽입 순서와 같다.

```text
version, basisTime, previousSessionDate, currency, session, adjustment,
priceScaleVerified, reason
session: calendar, tz, state, sessionDate
adjustment: method, basisFactor, actionsSince
actionsSince[]: date, type
```

- `version`은 항상 정수 `1`이다. `basisFactor`는 값이 있을 때 항상 JSON 실수다(정수 `1`이 아니라 `1.0`).
- `basisTime`·`previousSessionDate`·`currency`·`sessionDate`·`reason`·`basisFactor`는 원본처럼 `null`일 수 있다.
- `session.sessionDate`는 문자열이면 빈 문자열도 보존하고, 문자열이 아니면 `null`이다.
- `session.state`는 비어 있지 않은 문자열이면 그대로, 아니면 `"unknown"`이다.
- `session.calendar`는 `scope == "integrated"` 또는 `source == "toss"`이면 `"integrated"`, 아니면 `"regular"`다.
- `currency`는 시장이 KR이거나 `tz == "Asia/Seoul"`이면 `KRW`, US/continuous이거나 `tz == "America/New_York"`이면 `USD`다. 셸 경로는 원본처럼 코드가 아니라 빈 코드로 계산하므로 `KR` 접미사 코드라도 `tz`가 UTC이면 `USD`다.

날짜는 `str(value)[:10]` 뒤 CPython 3.14 `date.fromisoformat`이 받는 평문·기본·ISO 주 형식을 정규화한다(`2026-11-27`, `20261127`, `2026-W48-5`, `2026-W48`, `2026W485`, `2026W48`). 정규화 결과는 `YYYY-MM-DD`다. 직전 봉 날짜가 기준일과 같거나 뒤면 직전 세션 근거로 쓰지 않는다.

기업행동은 기준일 **다음 날짜만** 취하고, 종류를 `strip().lower()`한 뒤 `dividend`/`split`만 남겨 `(날짜, 종류)` 집합으로 중복을 없애고 사전순으로 정렬한다. 기준일 당일 행동은 기준 봉에 이미 반영된 것으로 본다.

### 2.3 판단 이유 우선순위

`reason`은 다음 순서로 정해지며, 하나라도 걸리면 `priceScaleVerified=false`다.

1. `basisTime` 또는 `previousSessionDate`가 없음 → `insufficient-history`
2. `source == "toss"` → `toss-basis-not-supported`
3. `source`가 yfinance/yahoo가 아님 → `adjustment-unverified`
4. 세션 상태가 `unknown` → `calendar-unavailable`
5. 계수가 없거나 `|계수 - 1| > 1e-9` 또는 기준일 이후 기업행동이 있음 → `adjustment-unverified`
6. 모두 통과 → `reason=null`, `priceScaleVerified=true`

원본의 바깥 예외 경계도 보존한다. `candles`가 bool/수처럼 `list()`할 수 없는 값이면 `_basis_shell`과 같은 결과(`basisTime=null`, 세션 미상, `insufficient-history`)를 돌려주고, f64 범위를 넘는 정수 계수는 CPython `float(int)`의 `OverflowError`와 같이 셸로 간다.

## 3. `fresh`

원본 병합 순서를 그대로 쓴다.

```text
{**out, "marketAsOf": last_t, "source": "yfinance",
 "delayStatus": "unknown", "barAsOf": null, **cache}
```

기존 키는 위치를 유지한 채 값만 바뀌고, 새 키는 뒤에 붙는다. `cache`가 마지막이므로 `source`·`marketAsOf` 같은 키를 덮어쓸 수 있다(원본과 같다). 입력 `out`/`cache`는 변형하지 않는다.

병합한 프레임은 `chart_market_calendar::judgment_metadata`에 그대로 넘긴다. 따라서 `marketSession`, `snapshotEligible`, `lastConfirmedTime`, `confirmed`, `nextConfirmationAt`, `confirmedPolicy`의 계산은 달력 단위의 실제 구현이 담당하며 이 crate는 복제하지 않는다. `now`는 원본의 암묵적 `datetime.now(timezone.utc)`를 대체하는 명시 주입값이다.

`tf`는 `judgment_metadata`/`confirmation_at`과 같은 문자열 규약을 쓴다(`D`·`W`·`M`·`H4`·`M5` 등). 달력 지원 범위 밖이나 잘못된 라벨은 원본처럼 확정을 보류한다.

## 4. 오류와 경계

두 함수 모두 `Result`를 돌려주지 않으며, 제품 JSON 형태에 대해 panic하지 않는다. 다음은 타입 경계에서 제외한 입력이다.

- `code`/`tz`/`source`가 문자열이 아님. 원본은 임의 객체를 받지만 제품 호출은 항상 문자열이다.
- `fresh`의 `out`/`cache`가 객체가 아님. 원본은 `TypeError`를 낼 수 있고, 이 단위는 `Map` 타입으로 컴파일 단계에서 막는다.
- `basisFactor`로 표현할 수 없는 JSON 비유한 수(`NaN`/`Infinity`). 프레임에서는 `null`(미상)로 넘기면 원본과 같은 `adjustment-unverified`가 된다.

그 밖의 의도적 축소와 원본 차이는 [검증 차이 기록](verification/DIFFERENCES.md)에 있다.
