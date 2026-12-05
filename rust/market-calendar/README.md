# chart-market-calendar

차트 보조기의 서버·저장 일봉 신선도 판정에 필요한 **정규장 달력**을 Python 원본에서 Rust로 옮긴 독립 crate다. 기존 `rust/` 워크스페이스에는 들어가지 않으며, 이 디렉터리 안에 자체 `[workspace]`를 둔다. 루트 `Cargo.toml`·기존 파일·동결 `data/results/experiments`는 건드리지 않는다.

## 1. 지원 범위와 원천

| 항목 | 값 |
|---|---|
| 원천 패키지 | `exchange_calendars` 4.13.2 |
| 원천 라이선스 | Apache-2.0 |
| 원천 저장소 | https://github.com/gerrymanoim/exchange_calendars |
| 고정 범위 | 2006-12-04 ~ 2027-12-03 |
| XNYS | 5,282 세션, `America/New_York` |
| XKRX | 5,179 세션, `Asia/Seoul` |
| 공식 일정의 분리구간 | 지원 범위 안 0건 |
| 압축 자료 | `data/sessions.bin`, 94,816 bytes |
| 자료 SHA-256 | `b0f69e88fa5d59192a02194efe500316525fb83fe8f10433d2485557771132ba` |
| 정규화 테이블 SHA-256 | `ca680f6c84b5ae5df0fc136e31b51b808c9f7fb75daa5fa6e8b4c7b583b61490` |
| 생성 시점(UTC) | `2026-12-03T13:23:30Z` |
| 생성 명령 | `./.venv/bin/python -I -B rust/market-calendar/tools/generate_calendar_data.py` |

`data/manifest.json`에 패키지 버전·라이선스 파일 해시·의존 라이브러리 버전·시스템 시간대 자료(`2026f`, 패키지 `2026.5`)·TZif 파일 해시·달력별 세션 수·경계·자료 해시·테이블 해시·쿼리 경계가 기록되어 있다. 라이선스 원문은 `LICENSE`와 `THIRD_PARTY_LICENSES/exchange_calendars-4.13.2-LICENSE`에 있다.

### 경계에 대한 중요한 원문 충실성

원본 `scripts/exchange_sessions.py::calendar_days`는 조회 날짜의 **이전 세션과 다음 세션을 모두** 요구한다. 따라서 고정 범위의 첫 세션(`2006-12-04`)과 마지막 세션(`2027-12-03`)은 각각 이전/다음이 없어 `exchange-calendar-unavailable`로 보류된다. 이 crate는 이 동작을 그대로 재현한다. 범위 밖 날짜도 평일 추정 없이 같은 오류로 보류한다.

`market_session`은 이 오류를 `state="unknown"`으로 바꾸며, `source`/`scope`는 원본과 같이 이미 선택된 정규장 표기를 유지한다. `sector_sessions`는 다음 세션을 요구하지 않으므로 마지막 세션에서도 64일 창이 성립한다.

## 2. 자료 형식

`data/sessions.bin`은 런타임에 `include_bytes!`로 들어가며, 제품은 파일·Python·네트워크를 읽지 않는다.

```
magic "MCALEND1"
u16 version=1
u16 calendar_count=2
calendar:
  u8 code_len + code (XNYS/XKRX)
  u8 tz_len + tz
  u8 flags (bit0: break rows exist)
  i32 first_day, i32 last_day, u32 session_count
  session[]:
    unsigned LEB128 day_delta (first is absolute days since 1970-01-01)
    u16 open_minute_utc, u16 close_minute_utc
    u16 break_start_minute, u16 break_end_minute (0xFFFF = 없음)
zone:
  u8 zone_count=2
  zone:
    u8 name_len + name
    u32 transition_count
    (i64 utc_epoch, i32 utc_offset_seconds)[]
```

- 시각은 UTC 기준 분 단위다. 원천 일정의 모든 개장·폐장은 분 정밀도이며 초·마이크로초는 0임을 생성 시 확인했다.
- 날짜는 세션 날짜의 그레고리력 날짜다. 휴장일은 행이 없는 것으로 표현하고, `calendar_days`는 조회 날짜 키에 빈 배열을 넣어 원본과 같은 모양을 만든다.
- 시간대 전이는 2006-01-01~2028-01-01 범위의 `zoneinfo` 관측값을 저장한다. 미국 DST가 바뀌는 날의 UTC 개장·폐장 시각은 일정 자체에 이미 반영되어 있고, 전이 표는 `checkedAt`/현지 날짜 계산에 쓰인다.
- 공식 범위에 분리구간이 없으므로 `break_*`는 전부 `0xFFFF`다. 분리구간 해석·상태 계산은 합성 fixture로만 시험한다(7절).

## 3. Rust API와 원본 대응

| 원본 | Rust | 비고 |
|---|---|---|
| `exchange_sessions.calendar_days(market, date)` | `calendar_days(Market, NaiveDate)` | 조회·이전·다음 3세션, 휴장일 빈 배열 |
| `time_contract.calendar_days(market, date, source)` | `calendar_days`, `market_session(..., source)` | 정규장 경로. TTL 캐시는 이식하지 않음 |
| `time_contract.market_session(code, now, source)` | `market_session(code, DateTime<Utc>, Option<&str>)` | 정규장·연속시장·Toss 미설정 상태 |
| `time_contract.confirmation_at(...)` | `confirmation_at(...)` | D/W/M/분봉, 마감+30분 |
| `time_contract.bar_confirmed(...)` | `bar_confirmed(...)` | 오류는 `false` |
| `time_contract.judgment_metadata(...)` | `judgment_metadata(...)` | `serde_json::Value` 입출력, 유효 입력은 원문과 동일 |
| `screener_data.expected_date(code, now)` | `expected_date(code, now)` | 마감+30분 경과 최신 정규 거래일 |
| `sector_screener._sessions(as_of)` | `sector_sessions(as_of)` | XNYS 최근 64 정규장 |
| Toss `/api/v1/market-calendar/{market}` 응답 검증 | `integrated_calendar_days(...)` | **합성 자료 전용**, 운영 연결 없음 |

`Market`은 `US`/`KR`/`Continuous`, `market_of(code)`는 원본 `_market`과 같은 접미사 규칙(`-USD`, `.KS`/`.KQ`, `^KS11`/`^KQ11`)을 쓴다.

### 원본과 같은 오류 이름

`exchange-calendar-unavailable`, `calendar-unavailable`, `unsupported-session-source`, `toss-calendar-unconfigured`, `no-trading-session`, `weekly-label-must-be-friday`, `monthly-label-must-be-month-end`, `weekly-session-unknown`, `monthly-session-unknown`, `bucket-session-unknown`, `date-out-of-bounds`, `invalid-calendar-interval`, `duplicate-calendar-date`, `calendar-date-mismatch`, `calendar-date-order`.

`calendar-unavailable`은 `sector_screener._sessions`가 64개/마지막 날짜 조건을 만족하지 못할 때 쓰는 원본 문자열이고, `exchange-calendar-unavailable`은 `calendar_days` 계열이 원본에서 감싸 던지는 문자열이다.

### 주입 지점

- `now`: 모든 상태·확정 판정에 `DateTime<Utc>`로 명시 주입한다. 라이브러리는 현재 시각을 읽지 않는다.
- `source`: `None`은 정규장 기본값, `"yfinance"`/`"yahoo"`/`"exchange-calendar"`는 정규장, `"toss"`는 미설정 상태, 그 밖의 문자열은 `unsupported-session-source`다.
- Toss 자격 증명·설정 파일·HTTP 클라이언트는 이 crate에 없다. `market_session(..., Some("toss"))`는 원본의 미설정 상태와 같이 `state=unknown`, `source=toss`, `scope=integrated`를 돌려준다.
- `judgment_metadata`의 `session` 인자도 주입할 수 있다. 명시 원천과 세션 원천이 다르면 원본처럼 세션을 버리고 다시 계산한다.

## 4. 정규장 계약

- **현재·이전·다음 영업일**: `calendar_days`가 조회 날짜, 이전 세션, 다음 세션을 반환한다. 휴장일은 조회 날짜 키가 빈 배열이다.
- **휴장**: 행이 없는 날짜이며 평일 추정을 하지 않는다. XNYS 추수감사절·크리스마스, XKRX 3·1절·5·5절 등을 실제 일정으로 확인했다.
- **조기마감**: XNYS 13:00 현지 마감(예: 2026-11-27, 2026-12-24), XKRX 15:00/16:00/16:30 마감과 10:00 개장(예: 2020-12-03, 2007-11-15)을 일정 값 그대로 쓴다.
- **시간대**: 저장된 UTC 시각과 TZ 전이 표를 사용한다. 2027-03-15 미국 DST 이후 개장은 13:30Z, 2026-11-02 이후는 14:30Z다.
- **분리구간**: 공식 범위에는 없지만 `CalendarDays`/`Interval`은 여러 구간을 보존한다. 분리구간 사이는 `break`, 첫 구간 전·마지막 구간 후는 `closed`다.
- **마감+30분**: `expected_date`는 `session_close + 30분 <= now`인 가장 최근 세션을, `confirmation_at`은 `session_close + 30분`을 정확히 쓴다. 21:29:59/21:30:00, 13:00 조기마감의 18:29:59/18:30:00 경계를 시험했다.
- **연속시장**: `BTC-USD` 등 `-USD`는 달력을 보지 않고 UTC 날짜 기준 `open`이다. `expected_date`는 `(now-30분).date() - 1일`이다.
- **섹터 64일**: `sector_sessions`는 XNYS 180일 창에서 최근 64세션을 취하고, 마지막이 요청일과 다르거나 64개가 아니면 `calendar-unavailable`로 보류한다.

## 5. Toss 범위

Toss 통합 달력은 원본에서도 API 키와 온라인 호출이 필요하다. 이 crate는 **운영 설정·요청을 구현하지 않는다.** `integrated_calendar_days`는 Toss 응답과 같은 JSON 모양을 받아 다음 규칙만 검증한다.

- `today`/`previousBusinessDay`/`nextBusinessDay` 세 역할
- KR은 `integrated`의 `preMarket`/`regularMarket`/`afterMarket`, US는 `dayMarket`을 포함한 네 구간
- 구간 정렬, `start < end`, 중복 날짜, `today.date` 일치, 이전 < 조회 < 다음
- 오류: `invalid-calendar-interval`, `duplicate-calendar-date`, `calendar-date-mismatch`, `calendar-date-order`

이 함수는 테스트에서만 호출되며 `market_session`의 Toss 경로에는 연결하지 않았다. Toss 상표·서비스와 이 crate는 무관하다.

## 6. 실행·검증

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo fmt --manifest-path rust/market-calendar/Cargo.toml --all -- --check

CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/market-calendar/Cargo.toml

CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/market-calendar/Cargo.toml --all-targets -- -D warnings

CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo run --offline --manifest-path rust/market-calendar/Cargo.toml -- verify
```

최종 결과: 테스트 22개 통과, `clippy -D warnings` 통과, `fmt --check` 통과, Rust 테이블이 Python 독립 실행 테이블과 바이트 단위 일치, 188개 쿼리 결과 차이 0. 상세 로그는 `verification/`에 있다.

## 7. 이식하지 않은 것과 미검증

- `time_contract`의 TTL 캐시(`_calendar_ttl`, `_CALENDAR_CACHE`)는 이식하지 않았다. 달력 조회는 순수 함수이며 캐시가 필요하면 호출자가 둔다. 캐시 만료 시각에 따른 관측 차이는 이 crate의 계약이 아니다.
- `daily_basis_meta`(가격 기준 메타)는 달력·세션 판정을 하지 않는 별도 순수 메타데이터라 이번 범위에서 제외했다.
- Toss HTTP·자격 증명·설정 감지·`_fresh`는 이식하지 않았다. Toss는 합성 검증만 있다.
- 시간대 이름은 `America/New_York`, `Asia/Seoul`, 그리고 분봉 계산용 `UTC`/`Etc/UTC`만 지원한다. 원본은 임의 IANA 이름을 받지만 제품 호출 경로는 이 셋이다.
- Rust 날짜 파서는 `YYYY-MM-DD`만 받는다. Python `date.fromisoformat`이 받는 ISO 주 날짜·비패딩 형식은 받지 않는다. 제품 저장 일봉 라벨은 `YYYY-MM-DD`다.
- `judgment_metadata`는 잘못된 프레임(배열 아님, `candles` 비배열, `time` 누락)에서 예외 대신 기본 메타를 돌려준다. 유효 프레임의 동작은 원문과 같다.
- 공식 일정 자체의 정확성은 `exchange_calendars` 4.13.2를 신뢰한 것이다. 별도 거래소 공지와 대조하지 않았다.
- Linux x86_64, CPython 3.14.4, pandas 3.0.5, 시스템 tzdata 2026f에서만 검증했다. Windows/macOS의 TZif 차이는 확인하지 않았다.
- 기존 Rust 서버·저장 계층에 연결하는 작업은 하지 않았다. 이 crate는 `rust/market-calendar` 안에서만 독립적으로 빌드된다.

## 8. 파일 지도

| 경로 | 내용 |
|---|---|
| `src/lib.rs` | 공개 API, 테이블 해시 래퍼 |
| `src/model.rs` | `Market`, `Interval`, `CalendarDays`, `MarketSession`, ISO 형식 |
| `src/data.rs` | `MCALEND1` 파서, 내장 자료, 정규화 테이블 |
| `src/contract.rs` | `calendar_days`, `market_session`, `confirmation_at`, `bar_confirmed`, `judgment_metadata` |
| `src/screener.rs` | `expected_date`, `sector_sessions` |
| `src/integrated.rs` | Toss 모양 합성 검증(운영 연결 없음) |
| `src/query.rs` | CLI·시험 공용 JSON 질의 실행기 |
| `src/bin/market-calendar.rs` | `table`, `hash`, `verify`, `query` |
| `tools/generate_calendar_data.py` | 원천 → 압축 자료·manifest 생성 |
| `tools/reference_table.py` | 원본 테이블 독립 실행 |
| `tools/reference_queries.py` | 원본 쿼리 독립 실행 |
| `tools/compare_queries.py` | 결과 대조 |
| `tests/reference.rs` | 테이블·188쿼리·출처 해시 회귀 |
| `tests/contract.rs` | 경계·휴장·DST·조기마감·연속시장·64일 |
| `tests/synthetic.rs` | 분리구간·Toss 합성 |
| `verification/` | 실행 로그, 원본/Rust 테이블, 쿼리 결과, 환경 기록 |
