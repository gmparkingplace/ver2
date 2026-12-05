# 독립 Rust chartctl

패키지·실행기 이름은 `chartctl`이다. 제품은 Python·Node·기존 JavaScript 실행이나 원문 읽기를 하지 않는다. 소스 변경 범위는 이 디렉터리뿐이며 작업공간 등록·루트 잠금 파일 관리는 상위 담당자가 맡는다.

## 실행

```sh
cargo build --offline --manifest-path rust/chartctl/Cargo.toml
rust/target/debug/chartctl --help
rust/target/debug/chartctl --url http://127.0.0.1:포트 tabs
rust/target/debug/chartctl --url http://127.0.0.1:포트 --tab 탭식별자 view --symbol SYNTH --tf D --period 3M --as-of latest
```

위 주소는 사용자가 명시한 실행 예시다. 개발 시험은 실제 앱·설정·공급처에 연결하지 않으며, 각 시험이 만든 임시 루프백 서버만 사용한다. `--url`만 지정하고 명령을 빠뜨리면 종료값 2이며 연결하지 않는다. 명령을 지정한 제품 실행은 원본처럼 `CHART_ASSISTANT_URL` 또는 기본 주소를 사용할 수 있다. 시험에서는 항상 임시 주소를 명시한다.

## 지원 구간

- `tabs`, `result ID`: 제어 조회 결과를 그대로 출력한다. `result`가 `queued`를 반환해도 원본처럼 조회 자체 종료값은 0이다.
- `inspect`, `view`, `auto on|off`: 명령 본문을 전송하고 같은 명령 식별자를 400ms마다 조회한다. 초기 응답 이후 48초 마감, 최종 `done`만 종료값 0이며 화면 오류·거절·마감 대기는 응답 JSON과 종료값 2다. 큐 등록을 화면 적용 성공으로 간주하지 않는다.
- `patterns`: 원본 주기·종류와 기본값을 보존한다.
- `events list`: 커서·종목·주기 순서를 보존한다. `events show`는 사건을 먼저 읽은 뒤 그 사건의 `basisSnapshotId`로 스냅샷을 읽는다.
- `monitor status|start|pause`: 시작·일시정지는 세션 토큰을 먼저 읽고 별도 헤더로 POST한다.
- `vp`: HTTP 조회 20초, 오류·빈 봉 검사, 최신 인덱스와 정확한 날짜의 **첫 일치** 인덱스를 확인한 뒤 `chart-volume-profile`의 `build_at`을 직접 호출한다. 라이브러리의 JS JSON 직렬화 경계를 거쳐 원본 숫자 표기를 재현한다. `jsOrigin`은 구현 출처가 아니라 **종전 배치의 호환 식별자**다. `repo-tree`, `server:/volume-profile.js`, `server:/results/dashboard/volume-profile.js`를 명시 보존하며 어떤 JS도 읽거나 HTTP로 받지 않는다. 실제 구현 출처는 Rust 라이브러리다.
- `low`: `chart_low_entry::low`와 `read_cache`를 같은 프로세스 안에서 직접 호출한다. JSON 단일 프레임·배열·`{frames:[...]}` 또는 SQLite `entries`를 읽고 전체 판단 배열을 출력한다. 자료 선택은 비어 있지 않은 `--input` > `--cache` > `--project`의 `logs/market-cache.sqlite3`다. 앞선 입력이 실패하면 뒤 입력으로 대체하지 않는다. 프로젝트 생략 시 배치 메타데이터 또는 실행기 조상 프로젝트를 사용한다. HOME·PATH·공급처·HTTP를 사용하지 않는다.

## 독립 배치 이관 접점

두 스킬 배치 모두 Python 스크립트 대신 동일한 Rust 실행기를 배치해야 한다. 설치 파일·바로가기·스킬 안내 수정은 이 작업 범위가 아니므로 아직 수행하지 않았다. 실행기 옆의 `chartctl.deployment.json`은 다음처럼 설치자가 명시한다.

```json
{"jsOrigin":"server:/volume-profile.js","project":"../chart-project"}
```

- `jsOrigin`은 위 세 값만 허용한다. 환경변수 `CHARTCTL_JS_ORIGIN`이 메타데이터보다 우선한다. 저장소 안 실행기의 조상에 `rust/chartctl/Cargo.toml`이 있으면 `repo-tree`를 선택한다. 저장소 밖에 복사했는데 설정이 없으면 추측하지 않고 오류를 낸다. 임시 외부 `CARGO_TARGET_DIR`에서 실행할 때도 명시해야 한다.
- `project`의 상대 경로는 실행기 옆 기준이다. `--project`는 현재 작업 경로 기준이며 메타데이터보다 우선한다. 명시 `--input`·`--cache`에는 프로젝트가 필요 없다. HOME에서 설정이나 실제 사용자 자료를 자동 탐색하지 않는다.
- 원본 설치본은 첫 정적 경로가 실패하면 두 번째 JS를 받아 배치값을 결정했다. Rust는 정적 요청을 하지 않으므로 설치자가 원래 제공하던 경로를 지정해야 한다. 서버의 정적 경로가 바뀌면 배치값도 설치자가 갱신해야 한다. 설정 없이 자동 판별한다고 주장하지 않는다.
- 원본은 명시 JSON이 있어도 먼저 `--project` 아래 JS 도구를 실행했다. Rust에는 그 런타임 의존성이 없으므로 유효한 명시 입력은 없는 프로젝트에서도 성공한다. 이 이관 차이는 자체 시험으로 분리하며 원본 실패를 성공 일치로 세지 않는다.
- `chart-low-entry`는 별도 `[workspace]`다. 이 패키지는 상대 `path` 의존성만 추가했다. 상위 작업공간 등록·루트 잠금 갱신은 팀장이 맡는다. 검증은 네 패키지의 임시 복사 작업공간에서 했으며 원본 루트 잠금은 바꾸지 않았다.

## 보존한 계약

두 원본 독립 배치의 스크립트는 바이트 단위로 같다. 일반 HTTP 요청의 연결·읽기 제한은 8초, 매물대 조회는 20초이며 HTTP 실패를 자동 재시도하지 않는다. 화면 명령 조회만 원본 순서로 반복한다. JSON은 두 칸 들여쓰기·마지막 줄바꿈·UTF-8·입력 키 순서·중복 키의 최초 위치/마지막 값·정수 종류·`1.0`·`-0.0`·Python 지수 자릿수를 보존한다. 로컬에 이미 있는 `ryu 1.0.23`을 사용한다. Rust 표준 부동소수점 출력은 반올림 중간값에서 Python과 달라 그대로 쓰지 않는다. 요청 JSON은 원본 `json.dumps`의 기본 공백과 ASCII 이스케이프를 사용한다.

도움말은 16개 명령 문맥에서 두 원본을 대조하고 고정했다. 바뀌는 부분은 독립 실행기 이름 `chartctl.py` → `chartctl`뿐이다. 설명은 원본 계약 그대로 보존했다. 외부 원본 파일이 없어도 내장 도움말을 볼 수 있다.

## 안전 차이와 남은 제약

- 허용 URL은 `http`의 `127.0.0.1`·`localhost`뿐이다. 자격·경로·쿼리·조각·그 밖의 호스트를 허용하지 않는다. `localhost`를 해석한 주소도 모두 루프백인지 확인한다.
- 환경변수의 HTTP 프록시를 사용하지 않는다. 리디렉션은 같은 루프백 대상도 따라가지 않고 원래 요청의 HTTP 오류로 처리한다. Python 원본의 외부 프록시·리디렉션 전송 가능성은 재현하지 않는다. 이것은 승인된 안전 요구에 따른 차이다.
- 일반 응답은 원본처럼 `NaN`·`Infinity` 표기를 보존하지만 매물대 라이브러리 입력에서는 JSON 표준 밖 비유한 수를 명시적 오류로 거부한다. 정상 유한 OHLCV는 직접 계산한다.
- 응답은 UTF-8 JSON을 지원한다. UTF-16/UTF-32 응답, 단독 서로게이트는 지원하지 않는다. 깊이 256·응답 64MiB 안전 상한이 있다. 이 경계와 비정상 HTTP 응답은 원본의 제한 없는 동작과 다르며 동등 통과로 세지 않는다.
- 일부 비정상 인자 문법 전체를 `argparse`와 완전히 대조하지 않았다. 특히 잘못된 포트, 비ASCII 정수, 옵션 뒤 임의 토큰 및 이스케이프가 필요한 특이 오류 문자열은 남은 호환 검토 범위다. 정상 명령·실제 문서 도움말·대표 인자 실패를 대조했다.
- 원본의 손상된 서버 응답에서 발생하는 미처리 `KeyError`·`TypeError`의 Python 추적문 대신 잘못된 로컬 응답 오류와 종료값 2를 낸다. 정상 서버 계약과 분리된 차이다.
- `low` 입력의 잘못된 JSON은 Rust 파서 오류 문구이며 JS 파서 문구와 다르다. 없는 SQLite도 읽기 전용 오류와 종료값 2지만 원본 Python 추적문을 재현하지 않는다. JSON 밖 비유한 수, UTF-16/32, 잘못된 프레임 형식 전체는 지원 동등성을 보장하지 않는다. `audit-low-entry.js` 전용 `--audit`·`--detail`·`--now`·`--out`은 원래 Python chartctl에도 없던 옵션으로 이 입구에 추가하지 않았다. 현재 시각은 제품에서 밀리초로 엔진에 직접 넘긴다.
- 운영 공급처·사용자 서버·설치본·독립 운영 배포는 검증하지 않았다. 전체 앱 이식 완료나 전환 승인을 뜻하지 않는다.

## 검증

```sh
cargo test --offline --manifest-path rust/chartctl/Cargo.toml
cargo clippy --offline --manifest-path rust/chartctl/Cargo.toml --all-targets -- -D warnings
python3 -B rust/chartctl/tests/oracle.py --binary rust/target/debug/chartctl
python3 -B rust/chartctl/tests/oracle.py --binary rust/target/debug/chartctl --slow
python3 -B rust/chartctl/tests/vp_deployment.py --binary rust/target/debug/chartctl
python3 -B rust/chartctl/tests/low_oracle.py --binary rust/target/debug/chartctl --report rust/chartctl/low-comparison.json
```

최종 Rust 자체 시험 **31개**, 전체 대상 Clippy 경고 오류 검사, 서식 검사를 통과했다. 기존 실제 시간 포함 대조 **72개 = 완전 일치 70개 + 안전 차이 2개**다. 이전 VP 5개의 식별자 예외를 제거하고 전체 출력을 실제 비교했다. 별도 설치 배치 **4개**는 두 정적 경로와 최신/과거 조합 모두 전체 출력·오류·종료값이 같으며 Rust 정적 JS 요청은 0개다. `low` 실제 프로세스 대조 **71개** 중 성공 **65개 전부 전체 JSON과 출력 바이트 일치**, 원본 오류와 바이트가 같은 **5개**, 없는 SQLite 오류의 런타임 추적문 차이 **1개**다. 성공 필드를 제외하거나 수치 허용오차를 적용하지 않았다. 합성 SQLite는 전후 SHA-256과 파일 목록이 같았고 빈 HOME/PATH를 확인했다. 상세 입력·원본/후보 전체 출력은 [대조 기록](<low-comparison.json>)에 남겼다.

Rust 자체 시험은 원본 런타임이 없어도 실행된다. Python 대조기는 개발 전용이며 두 원본과 Rust 실행기를 자기 임시 HTTP 서버에만 연결한다. 경로·순서·요청 본문·관련 헤더·표준출력·표준오류·종료값을 비교한다. 한 번의 수치 응답에 고정 난수 1,500개와 8개 경계 부동소수점을 넣었다. 도움말 시험 16개도 포함한다. `--slow`는 실제 48초 화면 확인 마감과 8초 소켓 제한을 대조하며 세 구현을 순서대로 실행하므로 약 3분이 걸린다. 원본 런타임은 제품 의존성이 아니다.

자동 이식 도구의 기존 위임 입구·소스 래퍼·자동 전체 앱 기록은 사용하지 않았다. 사용자가 승인한 독립 제품·범위 제한을 우선하여 수동 Rust 구현과 이 디렉터리의 합성 대조기로 증명한다. 따라서 자동 도구의 전체 앱 `gate`·전환을 통과했다고 주장하지 않는다.
