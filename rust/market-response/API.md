# API — chart-market-response

원본: `scripts/serve_dashboard.py` **작업본** 294~312행 `_with_meta` (폐구간).
이 저장소의 `HEAD`에 있는 같은 이름의 함수는 다른 판본이며 기준이 아니다.

| 위치 | SHA-256 |
|---|---|
| 원본 함수 본문 294~312행 | `e6b55ce20afc5ffe283b8f1d1050ab033ae2ccc0c6e62e156a7b8e412b79caa2` |
| 원본 파일 전체 | `6348fb29c7ee2d6dc83181790b4642e50a1e92c8ccf5b9006d237eedd4e26293` |
| `HEAD`의 `_with_meta` 본문(참고, 기준 아님) | `a31e84902db0e8bd26e148cba1976870c992db4fcf65bf95bea52be74169f380` |

## 공개 서명

```rust
pub const ORIGINAL_SOURCE: &str; // "scripts/serve_dashboard.py:294-312"

pub fn with_meta(
    payload: &serde_json::Value,
    cache: &serde_json::Value,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<serde_json::Value, Error>;

pub fn with_meta_with<D: Deps + ?Sized>(
    deps: &D,
    payload: &serde_json::Value,
    cache: &serde_json::Value,
) -> Result<serde_json::Value, Error>;

pub struct Live { /* 현재 시각만 보관 */ }
impl Live {
    pub fn new(now: chrono::DateTime<chrono::Utc>) -> Self;
}

pub trait Deps {
    fn market_of(&self, code: &str) -> String;
    fn market_session(&self, code: &str, source: Option<&serde_json::Value>) -> serde_json::Value;
    fn judgment_metadata(
        &self,
        out: &serde_json::Value,
        code: &str,
        tz: &str,
        tf: &serde_json::Value,
        session: Option<&serde_json::Value>,
    ) -> serde_json::Map<String, serde_json::Value>;
    fn daily_basis_meta(
        &self,
        code: &str,
        tz: &str,
        candles: &serde_json::Value,
        factors: Option<&serde_json::Value>,
        actions: Option<&serde_json::Value>,
        session: Option<&serde_json::Value>,
        source: &str,
    ) -> serde_json::Value;
}

pub enum Error {
    PayloadNotMapping(&'static str),
    SymbolNotString(&'static str),
    CacheNotMapping(&'static str),
    WeeklyNotMapping(&'static str),
    MonthlyNotMapping(&'static str),
}
impl Error {
    pub fn python_message(&self) -> String; // "<클래스>: <메시지>"
}
```

`with_meta`가 제품 입구다. `with_meta_with`는 기록 재생 시험과 후속 연결을 위한
의존성 주입 원형이며, 제품 경로는 `with_meta` → `Live` 하나뿐이다.

## 원본 호출 대응

| 원본 `_with_meta` | Rust `Live`가 실제로 호출하는 함수 |
|---|---|
| `market_of(sym)[0]` | `chart_market_calendar::market_of(sym).timezone()` |
| `market_session(sym, source=payload.source)` | `chart_market_calendar::market_session(sym, now, source)` → `MarketSession::to_json()` |
| `judgment_metadata(out, sym, tz, tf, session=session)` | `chart_market_calendar::judgment_metadata(out, sym, tz, tf_text(tf), now, Some(session))` |
| `daily_basis_meta(sym, tz, candles, session=session, source='toss')` | `chart_frame_meta::daily_basis_meta(sym, tz, Some(candles), None, None, Some(session), Some("toss"))` |

기존 `chart-market-universe`에도 같은 규칙의 `market_of`가 있지만, 판정 계층이 이미
`chart-market-calendar`의 시장 분류로 세션을 고르므로 시간대도 같은 함수에서 얻어 두
분류가 갈라지지 않게 했다(`-USD`→UTC, `.KS`/`.KQ`/`^KS11`/`^KQ11`→Asia/Seoul, 그 외
→America/New_York로 동일).

`chart-frame-meta`는 task59로 예고된 crate이며, 이 작업공간에 이미 있는 공개 함수를
그대로 쓴다.

```rust
pub fn daily_basis_meta(
    code: &str,
    tz: &str,
    candles: Option<&Value>,
    factors: Option<&Value>,
    actions: Option<&Value>,
    session: Option<&Value>,
    source: Option<&str>,
) -> Value;
```

주입 스텁으로 대체하지 않고 **실제 함수에 연결**했으며, `tests/oracle.rs`의
`live_daily_basis_is_the_frame_meta_function_output`이 같은 인자의 직접 호출과 결과가
같은지 확인한다. `Cargo.toml`은 `chart-market-calendar`와 `chart-frame-meta`를 **경로
의존성**으로 잡고, `Cargo.lock`은 새 작업공간 안에서만 생성했다. 루트
`rust/Cargo.lock`은 건드리지 않았다.

### 입력 경계에서의 두 가지 변환

* `source`가 문자열이 아니면 원본은 달력 원천 선택에서 거부해 `unknown` 세션을 만든다.
  `source_text`는 그 경우 빈 라벨을 넘겨 같은 결과를 낸다(`null`은 "설정 기본").
* `tf`가 문자열이 아닌 `null`이면 판정 계층은 `"D"`와 같게 동작하므로 `"D"`를 넘긴다.
  단, `dailyBasisMeta` 계산 조건은 원본과 같이 **문자 그대로 `"D"`인지**를 본다.

## 계약(원본에서 그대로)

1. `payload.symbol`로 `tz`를 정한다.
2. `payload.source`로 세션을 **한 번만** 고르고 루트·주·월이 그 객체를 공유한다.
3. `cache`는 얕은 병합이며 기존 키 순서를 보존한다.
4. 루트 `tf` 기본값은 `"D"`, 주·월은 `"W"`/`"M"`.
5. `dailyBasisMeta`는 `payload`의 `null`/없음 + `source == "toss"` + `tf == "D"`에서만
   계산하고, `false`·`{}`·기존 객체는 보존한다.
6. 주·월봉은 `payload`에 키가 있을 때만 만들고 기존 위치를 유지한다.

## 검증 수치 (이 단위만)

| 항목 | 결과 |
|---|---|
| 원본 기록 실행 | 2회, SHA-256 동일 |
| fixture | 35건(성공 24·실패 11), 98,975바이트 |
| 값·키 순서·바이트·예외 문구 차이 | **0** |
| 조립 재생 시험 | 35/35 (호출 순서·인자·병합 키 순서 포함) |
| 실제 달력·판정·기준 호출 시험 | 35/35 같은 바이트 |
| 세션 선택 횟수 | 27건 각 1회(성공 24 + 후반 실패 3), 선행 실패 8건 각 0회 |
| Toss 미설정 | `state=unknown`, `source=toss`, `scope=integrated`, 기준 `reason=toss-basis-not-supported` |
| Rust 시험 | 6 통과, 0 실패 |
| `cargo clippy -- -D warnings` | 경고 0 |
| `cargo fmt --check` | 차이 0 |
| 빈 환경(`env -i`) 시험 바이너리 | 6 통과 |
| 고정 의존성 | `Cargo.lock` 33개 항목(이 crate + 경로 의존 3 + 레지스트리 29), HTTP/TLS/네트워크 crate 없음 |

호출 예시(기록에서 확인한 횟수):

* `kr-weekly-monthly`: `market_of` 1 + `market_session` 1 + `judgment_metadata` 3
  (루트·W·M) — 세션은 하나.
* `toss-daily`: 앞의 3회 + `daily_basis_meta` 1회.
* `toss-basis-false`: `daily_basis_meta` 0회(기존 `false` 보존).
* `error-cache-list`: `market_of`·`market_session` 뒤 병합에서 실패 — 원본과 같은 순서.
* `error-monthly-null`: 루트·주봉 판정 뒤 월봉 병합에서 실패.

## 범위 밖 / 주장하지 않는 것

* 이 crate는 **라이브러리 단위**다. `rust/app`의 HTTP·조회 경로에 아직 연결하지
  않았으므로 "요청이 이 코드를 지나간다"는 것은 이번 확인에 포함되지 않는다.
* 실제 Toss 인증·네트워크는 쓰지 않는다. 미설정 상태의 원본 동작(unknown 세션,
  `toss-basis-not-supported`)만 대조했다.
* `tf`가 배열·객체인 입력은 원본 달력 계층이 `TypeError`를 삼켜 부분 결과를 내므로
  이 단위의 계약에서 제외했다. 기록에도 넣지 않았다. 제품은 문자열 `tf`만 보낸다.
* `payload`/`cache`/`weekly`/`monthly`가 매핑이 아니거나 `symbol`이 문자열이 아닌
  입력은 예외 문구까지 대조했지만, 그 밖의 비정상 JSON 형상은 다루지 않는다.
* 달력 원본과의 일치(공휴일·단축장·세션 경계)는 `chart-market-calendar` 단위의
  검증이며, 이 문서는 그 라이브러리를 통과한 결과를 다시 세지 않는다.
* 전체 앱 이식률·완성 여부는 이 단위로 판단하지 않는다.
