# 저장 일봉 스크리너 Rust 이식

`chart-screener-data`는 `scripts/screener_data.py`의 저장 자료·명시 단일 준비 계약을 제품 Rust로 옮긴 독립 `[workspace]`다. 이 폴더 밖 원본·루트 Cargo·다른 담당 코드는 수정하지 않았다. 상위 연결은 [API](API.md)를 따른다.

## 구현

- `symbol`·`codes_from_query`: 원본의 길이 제한·단일 값·ASCII 종목 문법·별칭 정규화·중복 제거·퍼센트 및 `+` 해독·오류 상태와 원문.
- `row`·`frames_*`: 현재 저장 키의 Yahoo D만 읽고, 원본과 같은 단계 순서로 달력·자료 형태·일봉 날짜·저장 순서·지연·재조회와 확정을 검사한다. 행 하나의 손상은 다른 행을 막지 않는다. 제공처 오류 원문은 반환하지 않는다.
- `ScreenerData::remember`: 공개 필드만 깊은 복사, 최대 64개, 발행 시 최근 순서 이동. 읽기는 순서를 움직이지 않는다. 같은 `dataRevision` 정정도 별도 발행 번호를 얻는다.
- `SavedSource::Disk`: `chart-market-store::read_snapshot`을 직접 사용한다. 없는 DB 생성·스키마 이관·저장 서비스 생성이 없다. `Opened`는 상위가 이미 연 `MarketStore::get`만 호출한다.
- 달력의 `expected_date`, `market_session`, `confirmation_at`, `judgment_metadata`를 직접 호출한다. 제품은 Python·Node·명령 실행·네트워크·설정 탐색을 하지 않는다.
- `prepare_one`: 상위가 인증한 단일 콜백, 명시 수집 의도, UTC/단조 시계 주입, 앱 공용 인스턴스의 비차단 단일 잠금, 종목별 3초 중복 제한, 실패 뒤 잠금 해제와 쿨다운 보존, 오류 가림.

원본 `row`에는 OHLC/거래량 수치의 상세 품질 검증이 없다. 이 단위도 임의로 추가하지 않는다. 해당 검증과 수집된 봉의 가격 기준은 원본의 다른 단계 또는 상위 수집기 책임이다.

## 원본 고정 결과

원본 소스 6개를 임시 디렉터리에 복사하고 설정·공급처·수집 관련 모듈을 접근 금지 더블로 바꿨다. 실제 `market_cache.read_snapshot`과 실제 SQLite API를 사용하지만 DB는 시험 안에서 새로 만든 합성 자료뿐이다. 달력은 개발 환경의 실제 `exchange_sessions`를 사용한다. 원본 `time_contract.judgment_metadata`를 그대로 실행하며 간이 판단 함수로 대체하지 않았다.

| 기록 | 원본 두 실행의 SHA-256 | Rust 대조 |
|---|---|---|
| `oracle/expected.jsonl`·`second.jsonl` | `a6b57c7a28793f4c0c6f55d84e1987e4c387a21c52ea0bec3f4b0f1cf2e11bd4` | 반환 객체와 실제 Body 직렬화 **94/94** |
| `oracle/race-expected.json`·`race-second.json` | `112d7296ddaf40095f4a8a3b9321579c5a2a5b0422cd33415346455fee076e37` | 준비·조회·동일 원천 개정 교차 전체 본문 일치 |
| `oracle/datetime-expected.jsonl`·`datetime-second.jsonl` | `ccc5454b0e934697e0e44afd9692c2b348e26c66dfbdcd374c1874336162bba9` | 시각 구문·전체 행 **15/15** |

첫 기준을 다시 기록하지 않고 추가 시각 경계는 별도 파일로 고정했다. 각 기준에는 숫자·배열·원천 시각·판단 메타·반환 이유와 키 순서가 포함된다. `source` 기록에는 복사한 원본의 SHA-256이 있다.

### 순서의 두 계약

- 직접 `row` 또는 디스크 입력은 허용 필드를 **입력 삽입순서**로 남긴다.
- 원본 `remember`는 `frozenset` 순회 순서여서 프로세스 해시 시드에 따라 전송 키 순서가 바뀐다. 원본 기준은 **`PYTHONHASHSEED=0`**으로 통제했다. Rust 메모리도 그 고정 순서를 사용한다. 키 정렬로 기준을 완화하거나 원본이 시드 간 바이트 안정성을 가진다고 주장하지 않는다.
- `FRAME_FIELDS` 상수는 원본 선언 순서 33개를 그대로 제공한다. 메모리 발행 순서는 별도 고정 표이며 일반 행의 입력 순서와 구분한다.

## 검증

아래는 2026-12-03 개발 환경에서 모두 통과했다. 운영 서버나 포트는 열지 않았다.

```sh
cargo fmt --manifest-path rust/screener-data/Cargo.toml -- --check
cargo fmt --manifest-path rust/screener-data/feature-union/Cargo.toml -- --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/screener-data/Cargo.toml
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/screener-data/Cargo.toml --all-targets -- -D warnings
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/screener-data/feature-union/Cargo.toml
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/screener-data/feature-union/Cargo.toml --all-targets --no-deps -- -D warnings
```

독립 시험 **7개**, 유니온 시험 **7개** 통과. 유니온은 원본 일봉 계산기·차트 명령·패턴 API·섹터 탐색·JSON·저장소·달력을 같은 의존 그래프에 넣어 `preserve_order`, `float_roundtrip`, `arbitrary_precision`, chrono `serde` 기능이 동시에 켜진 상태에서 같은 시험 전체를 실행한다. 타인 작업공간 멤버 목록은 바꾸지 않았다. 타인 라이브러리의 모든 시험이 통과했다는 의미는 아니다.

경쟁 검증은 대기 시간 추측 없이 이벤트/채널로 순서를 고정했다. 준비 콜백이 멈춘 동안 GET은 이전 정상값을 읽고, 두 번째 준비는 409, 같은 개정의 정정 발행은 stamp가 바뀌고, 먼저 시작한 준비가 마지막에 발행한 값은 그 준비값으로 교체된다. 이것이 원본의 실제 마지막 발행 우선 동작이다. 응답 캐시는 이 단위에 없으므로 상위는 시작/끝 stamp가 다르면 완료 응답을 캐시하지 않아야 한다.

추가 시험은 없는 DB/구스키마 미이관·파일 바이트 불변·다른 공급처/주기/구버전 키 배제·손상 JSON 격리·열린 저장소 읽기·외부 연결 커밋에 대한 `SnapshotReader`/`MarketStore` stamp 변화를 확인한다.

`rust-anything gate rust/screener-data --json`도 시도했지만 `rust-anything.json`이 없어서 종료 코드 2였다. 이 라이브러리는 제품용 Python bridge가 아니라 독립 Rust API로 직접 작성했으므로 bridge 메타를 꾸며 게이트 통과를 표시하지 않았다. 위 Cargo 검사와 독립 원본 대조가 실제 검증 근거다. 성능 개선 목표나 벤치 수치는 주장하지 않는다.

## 한계와 상위 인계

1. HTTP 핸들러·Host/Origin·세션·승인·본문 길이·중복 JSON 키 검사는 상위 담당이다. `explicit`은 수집 의도만 표현하며 인증 증거가 아니다. 제품용 콜백은 실패를 `Result::Err`로 반환해야 한다. Rust panic의 복구를 보장하지 않는다.
2. 실제 Yahoo·Toss·사용자 DB·키·계좌·개인 설정·실제 서버·데스크톱 사용자 흐름은 실행하지 않았다. 이 단위의 함수와 합성 저장소 흐름만 검증했다. 상위 Route 및 화면 연결 후의 사용 흐름 검증은 별도로 필요하다.
3. 달력은 의존 단위의 고정 범위와 보수적 경계를 그대로 따른다. 범위 밖은 `calendar-unavailable` 보류다. 달력 API가 손상 프레임을 관대하게 처리하는 부분은 원본 `row`의 바깥 예외 경계를 이 단위에서 보완했다.
4. 시각은 시간대 있는 RFC3339·공백/한 문자 구분자·일반 compact 날짜 및 offset·분/시 생략을 지원하고 마이크로초로 절삭한다. Python의 모든 ISO 주 날짜·분수 offset 같은 비제품 시각 구문 전체를 지원한다고 주장하지 않는다. 원천 `fetchedAt` 문자열은 응답에서 원문 그대로 보존한다.
5. 여러 행 전체의 저장소 트랜잭션 격리는 원본에도 없다. 메모리 조회는 행마다 별도 잠금이며 디스크도 행별 읽기다. 한 번의 여러 행 응답에 구/신 발행이 섞일 수 있다. 응답 캐시 일관성은 상위 stamp 대조 책임이다.
6. 메모리 발행 번호는 인스턴스 내부 식별자다. 원본의 객체 identity와 같은 변경 감지 의미만 제공하며 외부 wire 값이 아니다. 서로 다른 인스턴스·프로세스 번호를 비교하지 않는다.
7. 원본 Python은 `oracle/*.py` 개발 대조에만 남는다. Cargo 일반 시험은 고정 결과만 읽어 Python 없이 실행한다. 기준 후보를 자동 재기록하는 제품 경로는 없다.
