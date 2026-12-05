# task-60 범위와 미구현

## 포함

- `.local.json` 읽기와 CPython `json.loads` 기본 동작에 맞춘 설정 파서.
- `opt_in.opted_in`과 7개 opt-in 스위치, `sector_feature.enabled`의 기본 켜짐 예외.
- `serve_dashboard._provider_choice`의 환경 우선·H4 키 분기·정확한 값 집합·기본 Yahoo.
- `sector_watch._gate`의 세 사유 우선순위.
- `monitor_service.start_runtime`·`handle`의 동의 조건.
- `pattern_service.handle`의 동의 조건, `attach`의 조기 반환 조건과 가족별 스위치.
- `_pattern_attachment`의 부착 함수 선택.
- 감시 기본 규칙(`flag`,`horizontal`, 선택적 `triangle`)과 한도 상수.

## 제외

- `market_cache.services()`·`MarketCache`·SQLite·스케줄러·수집기. `chart-market-cache`가
  이미 맡는다. 이 단위는 그 라이브러리를 열지, 말지 결정하는 동의만 제공한다.
- `pattern_service.evaluate`/`publish`/`attach`의 실제 계산·저장·HTTP. 수평 부착은
  `chart-pattern-publish`, 조회·사건은 `chart-pattern-api`가 맡는다.
- `monitor_service.watch_items`의 정규화·검증·중복 병합, `configure`/`control`,
  `monitor|settings-v1` 저장, 삼각수렴 규칙 이관, 상태·이벤트·작업자. 이 단위는 기본 규칙과
  한도 상수만 제공한다.
- `sector_watch`의 상태 파일(`logs/sector-etf-watch.json`), 잠금, 예산, 달력, 수집,
  상태 응답. 이 단위는 `_gate`의 사유만 제공한다.
- `sector_screener._catalog`의 v2 목록 선택·v1 대체, `sector_catalog` 로딩. 상위가
  `sector_explorer_v2()`로 경로를 고른다.
- `analysis_jobs`·`saved-api`·`offline-server`의 HTTP 봉투·세션·같은 출처 검사·응답
  상태. 이 단위는 조건 불리언만 돌려준다.
- `toss_market.credentials_path`·토스 인증·키·계정·주문. 비밀과 무관한 범위만 다룬다.
- 실제 공급처·네트워크·운영 DB·HOME·설치·실행기·감독기(supervisor)·자동 갱신.

## 알려진 한계

- **깊은 중첩**: 파서는 재귀 대신 명시적 스택을 써서 2만 단계를 처리한다. CPython
  3.14는 약 20만 단계에서 `RecursionError`를 내지만 이 단위는 그 예외를 재현하지 않는다.
  깊이 제한이 없으므로 메모리가 허용하는 한 계속 읽는다.
- **고립 대리문자**: JSON 문자열의 `\uD800` 같은 고립 대리문자는 Rust `String`에 담을 수
  없어 U+FFFD로 바꾼다. 키·공급처 값은 고정 ASCII라 판정이 달라지지 않는다. 다만 파일에
  실제 U+FFFD 키와 고립 대리문자 키가 함께 있으면 중복 키 접기가 원본과 달라질 수 있다.
  대상 키 이름과는 겹치지 않는다.
- **문자 인코딩**: 원본 `Path.read_text()`는 로케일 기본 인코딩을 쓴다. 기록기와 시험은
  UTF-8로 실행했다. UTF-8이 아닌 로케일에서 비ASCII 바이트가 있는 파일은 원본과 다를 수
  있다. 잘못된 UTF-8은 양쪽 모두 설정 오류로 처리한다.
- **환경 스냅숏**: `Env`는 호출자가 만든 고정 스냅숏이다. 원본은 호출할 때마다
  `os.environ`을 읽는다. 프로세스 중 환경이 바뀌는 경우 호출자가 새 `Policy`를 만들어야
  한다. 파일은 호출마다 다시 읽으므로 실행 중 변경이 반영된다.
- **읽기 오류 종류**: 파일 없음과 디렉터리는 기록했다. 권한 거부·FIFO·심볼릭 링크
  루프는 별도 사례로 기록하지 않았다. 모두 `Config::Io`로 접혀 원본의 `OSError`와 같은
  거짓/기본값이 된다. FIFO는 원본과 마찬가지로 읽기 전에 멈출 수 있다.
- **예외 종류**: `PolicyError`는 원본에서 잡히지 않는 `AttributeError`만 표현한다. 이
  접점들에서 나머지 실패는 원본이 값으로 바꾼다. `RecursionError`·`MemoryError`는
  모델링하지 않는다.
- **감시 규칙 재읽기**: `default_watch_rules`는 삼각수렴 스위치를 한 번 읽는다. 원본
  `watch_items`는 규칙이 없는 항목마다 다시 읽는다. 항목별 파일 변경·오류를 재현하지
  않는다. 반환되는 규칙 목록 자체는 원본의 `sorted(set(...))`과 같다.
- **정규화 제외**: 감시 항목의 `profile`/`enabled`/`name`/`note`/`groups` 검증, 건너뜀
  문자열(`str(raw.get('symbol'))`), 100/20/3 한도 집행은 이 단위에 없다. 상수만 있다.
- **게이트 관찰**: `monitor_start`·`monitor_http`·`patterns_http`의 기준 기록은 실제
  작업자·저장소·HTTP 응답 전체가 아니라, 가짜 `services`/`_reply`와
  `market_cache.services()`의 센티널로 정규화한 **게이트 결과**다. 실제 서비스 반환은
  상위 단위의 대조가 필요하다.
- **패턴 부착**: `pattern_attach_any`는 원본 `attach`의 조기 반환 조건만 옮겼고 기준
  기록 없이 Rust 단위 시험으로만 확인했다. 가족별 `shared-cache-disabled`/`unsupported`
  필드 생성과 계산은 `chart-pattern-publish`의 몫이다.
- **동시성**: 설정 파일을 잠그지 않는다. 원본도 호출마다 잠금 없이 읽는다.

## 상위 연결 시 주의

- `analysis_jobs::AnalysisApi::new(..., consent, ...)`의 `consent`는
  `move || policy.shared_cache().unwrap_or(false)`처럼 넘길 수 있다. 원본은 비객체
  파일에서 `AttributeError`로 요청을 실패시키지만 이 클로저는 거짓으로 접는다. 실패
  매핑을 원본과 맞추려면 상위에서 오류를 별도로 처리해야 한다.
- `pattern_api::Features`는 가족 비트마스크만 받고 `handle`은 `features.any()`만 본다.
  원본의 `patterns-disabled`는 **가족이 하나도 없거나 공유 캐시가 꺼짐**일 때다. 라우터가
  `policy.patterns_http()`를 함께 확인하거나, 캐시가 꺼져 있으면 빈 `Features`를 주어야
  한다. 현재 `chart-pattern-api`만 연결하면 캐시 꺼짐을 구분하지 못한다.
- `pattern_publish::attach(payload, now, horizontal_enabled, shared_cache)`에는
  `policy.horizontal_patterns()`와 `policy.shared_cache()`를 넘긴다. 플래그·삼각·구조·
  병행 근거의 실제 부착은 아직 Rust 게시 단위가 없다.
- `market_cache::MarketCache::open`은 `policy.shared_cache()`가 참일 때만 호출하고,
  `diagnostics(enabled, instance)`에는 그 값을 넘긴다.
- `screener_data`·`sector_explorer`에는 `policy.provider_choice(tf).as_str()`를 넘긴다.
  H4만 `h4Provider`를 쓰고 나머지 분봉은 `marketProvider`다.
- `sector_watch_gate()`의 `SectorGate::reason()`을 상태 사유로 쓴다. `None`이면 수집 가능,
  `Some(reason)`이면 원본 상태 문자열이다.
- 섹터 v2 목록 선택은 `policy.sector_explorer_v2()`로 고른다. `saved-api`의 오프라인
  섹터 경로는 `--catalog` 유무로 404를 내므로 기능 스위치와 다르다. 제품 서버 경로에서는
  스위치를 별도로 적용해야 원본과 같다.
- 감시 서비스 Rust 단위는 아직 없다. `monitor_start`/`monitor_http`/
  `default_watch_rules`/`MONITOR_*`를 새 단위가 직접 호출해야 한다.
