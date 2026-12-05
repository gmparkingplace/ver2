# 일봉 가격 기준·프레임 신선도 Rust 이식

`chart-frame-meta`는 `scripts/time_contract.py`의 `daily_basis_meta`, `_basis_day`·`_basis_factor`·`_basis_actions`·`_basis_currency`·`_basis_session`·`_basis_shell`, `_fresh`를 제품 Rust로 옮긴 독립 `[workspace]` crate다. 이 폴더 밖의 원본·루트 Cargo·다른 담당 코드·Python/JS·계산 버전·설치본은 수정하지 않았다.

## 1. 구현

| 원본 | Rust | 비고 |
|---|---|---|
| `daily_basis_meta` | `daily_basis_meta` | 출력 키 순서·null·`1.0`/`1`·이유 우선순위 보존 |
| `_basis_day` | `basis::basis_day` | CPython 3.14 `date.fromisoformat`의 평문·기본·ISO 주 형식 |
| `_basis_factor` | `basis::basis_factor` | 누락·bool·수·배열·문자열·객체의 원본 덕타이핑, 비유한/비양수 미상, 큰 정수 오버플로 셸 |
| `_basis_actions` | `basis::basis_actions` | 기준일 다음 날짜만, `dividend`/`split`, 중복 제거·정렬 |
| `_basis_currency` | `basis::basis_currency` | 시장 접미사 + 시간대, 셸은 빈 코드 |
| `_basis_session` | `basis::basis_session` | 이미 계산된 세션 사본만. 달력 조회 없음 |
| `_basis_shell` | `basis::basis_shell` | 검증을 암시하지 않는 기본값 |
| `_fresh` | `fresh` | 병합 순서 보존 후 `judgment_metadata` 직접 호출 |

기존 코어 재사용:

- `chart_market_calendar::judgment_metadata`를 `fresh`에서 **직접** 호출한다. 세션·확정·스냅샷 판정을 복제하지 않는다.
- 통화 시장 판정은 `chart_market_calendar::market_of`를 쓴다.
- 날짜 정규화는 `chart_market_calendar::iso_date`를 쓴다.
- `rust/core`의 `timing::assess`는 이 단위 뒤의 별도 판단 함수이며 `_fresh`/`daily_basis_meta` 구현이 아니다. 복제하지 않았다.

제품 라이브러리는 Python·Node·파일·환경 변수·네트워크·시계를 읽지 않는다. `fresh`는 `now`를 인자로 받고, 달력 자료는 `chart-market-calendar`의 내장 정적 자료만 쓴다.

## 2. 원본 고정 기록

`oracle/record.py`는 개발 대조 전용이며 제품 실행 경로가 아니다.

- `time_contract.py`, `exchange_sessions.py`, `intraday_timeframes.py`를 임시 디렉터리에 격리 복사했다.
- `toss_market`을 `enabled=False`, `CLIENT.get=금지`, `TossError=RuntimeError` 스텁으로 바꿨다. 설정 파일·자격 증명·HTTP·실서비스는 읽지 않는다.
- `time_contract.datetime`을 고정 시각 서브클래스로, `time_contract._now`를 고정 epoch로 바꿨다. `_fresh` 사례마다 UTC 시각 하나를 호출 전에 고정했다. `daily_basis_meta`는 시계를 쓰지 않는다.
- 봉·계수·기업행동·세션·프레임은 전부 합성 값이다. 달력은 설치된 `exchange_calendars` 4.13.2의 정적 일정이며, `chart-market-calendar`가 내장한 것과 같은 원천·같은 지원 범위(2006-12-04~2027-12-03)다.
- 같은 스크립트를 두 번 실행해 `/tmp`의 두 파일을 만들고 `cmp`로 바이트 동일을 확인한 뒤 그중 하나를 `oracle/expected.jsonl`로 고정했다.

| 항목 | 값 |
|---|---|
| 기록 수 | 100 (`basis` 62, `fresh` 38) |
| `expected.jsonl` SHA-256 | `c47ce1eefbabe8448462ea58fce64c5c3924d072142ef98174fb0c4392b3c12e` |
| 두 실행 | 바이트 동일 (`verification/record-two-runs.txt`) |
| 원본 해시 | `oracle/source.json` |

## 3. 검증 결과

원본 기록의 각 사례를 Rust 결과와 **전체 객체** 및 **정본 직렬화 바이트**로 비교했다. 바이트 비교는 제품 공통 유한 JSON 직렬화기 `chart_json_compat::dumps(..., Layout::Body)`를 쓴다(CPython `json.dumps(..., ensure_ascii=False)` 구분자·실수 표기).

| 구분 | 사례 | 결과 |
|---|---|---|
| `daily_basis_meta` | 62 | 객체·바이트 62/62 |
| `fresh` | 38 | 객체·바이트 38/38 |
| 합계 | 100 | 100/100 |

범주별 사례 수(중복 포함):

- 정상 검증 24, `insufficient-history` 15, `adjustment-unverified` 16, `calendar-unavailable` 5, `toss-basis-not-supported` 2.
- 통화 `USD` 59, `KRW` 3. 세션 달력 `regular` 57, `integrated` 5.
- 자료원 `yfinance` 55, `toss` 3, `yahoo` 1, `nasdaq` 1, 미지정 1, `exchange-calendar` 1.
- 주기 `D` 26, `H4` 4, `W` 3, `M` 3, `M5` 1, 미지원 라벨 `X` 1. 세션 상태 open 17, closed 19, unknown 2.
- 날짜: 평문·기본·ISO 주·시각 접두, 역순·중복·무효·월말/금요일 라벨·주말/휴장일.
- 가격 척도: `1.0`, 정수 `1`, 허용오차 안/밖, `0.985`, 빈 배열, `null`, bool, 음수·0, `1e-5`, `1e20`, 400자리 정수(오버플로 셸), 문자열·객체 덕타이핑.
- 병합: 누락·`null`·미래/무효 `fetchedAt`, `lastError` 참/거짓, `stale` 참/0, 캐시 덮어쓰기, 기존 판단 키 위치 유지.

검증 명령과 결과:

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --locked --manifest-path rust/frame-meta/Cargo.toml
# 5 unit + 5 contract + 2 oracle = 12 passed, 0 failed

cargo fmt --manifest-path rust/frame-meta/Cargo.toml -- --check
# exit 0

CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --locked --manifest-path rust/frame-meta/Cargo.toml \
  --all-targets -- -D warnings
# exit 0
```

`rust-anything gate rust/frame-meta --json`는 `rust-anything.json`이 없어 종료 코드 2였다. 이 crate는 제품용 Python bridge가 아니라 직접 작성한 독립 Rust 라이브러리이므로, 브리지 메타를 꾸며 관문 통과로 표시하지 않았다. 위 Cargo 검사와 원본 두 실행 대조가 실제 근거다.

## 4. 한계와 상위 인계

1. `daily_basis_meta`의 `code`/`tz`/`source`는 문자열 타입 경계다. 원본은 임의 객체를 받지만 제품 호출은 항상 문자열이다.
2. `fresh`의 `out`/`cache`는 `serde_json::Map`이다. 비객체 프레임은 원본에서 `TypeError`가 날 수 있으며 이 단위는 컴파일 단계에서 막는다.
3. `NaN`/`Infinity` 계수는 JSON `Value`로 표현할 수 없다. 프레임에서 `null`(미상)로 넘기면 원본과 같은 `adjustment-unverified`가 된다.
4. `fresh`의 판단은 `chart-market-calendar`의 기존 구현을 그대로 쓴다. 그 단위의 알려진 한계(잘못된 프레임에 대한 관대한 기본값, Toss 미설정)가 이 단위에도 적용된다. 유효한 프레임 100건에서는 원본과 객체·바이트가 같았다.
5. 달력 지원 범위와 원천 버전은 `chart-market-calendar`에 고정되어 있다. 다른 `exchange_calendars` 버전·범위를 가정하지 않는다.
6. 실제 Yahoo/Toss·사용자 설정·DB·네트워크·설치본·상위 HTTP/화면 연결은 이 단위에서 실행하지 않았다. 상위 연결 뒤의 사용 흐름 검증은 별도다.
7. 기록기 `oracle/record.py`는 개발 대조에만 남는다. Cargo 시험은 고정 JSONL만 읽으며 Python을 실행하지 않는다.

세부 차이는 [검증 차이 기록](verification/DIFFERENCES.md), 실행 증거는 [RESULTS](verification/RESULTS.md)에 있다.

## 5. 파일

- `src/lib.rs`: 공개 경계와 crate 문서
- `src/basis.rs`: `daily_basis_meta`와 `_basis_*`
- `src/fresh.rs`: `_fresh` 병합 후 `judgment_metadata` 호출
- `tests/oracle.rs`: 100건 전체 객체·바이트 대조
- `tests/contract.rs`: 키 순서·`1.0`/`1`·병합·캐시·불변성·잘못된 봉 기본값
- `oracle/record.py`, `oracle/expected.jsonl`, `oracle/source.json`: 격리 기록과 출처
- `verification/`: 두 실행 해시, Cargo 검사 로그, 관문 시도, 차이 기록
