# 작업 기록

## 2026-12-03 — 수평선 계산·사건·근거 게시

1. `rust-anything` 지침과 `whole-app.md`, 프로젝트 README·STATUS·WORKLOG, Rust 결정, 엔진 API, pattern-api 키/창/HTTP 연결, market-store 공개 트랜잭션을 읽었다. 실제 원본 입구가 `pattern_service.evaluate`이고 게시 함수는 저장소의 `pattern_publish`임을 확인했다. horizontal 원본과 관련 정정·재사용·비동기 경합 시험을 읽었다.
2. 가치 있는 최소 원자 단위를 계산 결과만 복제하는 것이 아니라 수평선 계산→개정 조정→불변 근거→사건/결과 동시 게시로 정했다. API를 조기에 작성해 상위에 알렸다. 기존 엔진·저장소·키/표시 창을 직접 의존하고 중복 구현하지 않았다.
3. 수집·설정을 주입한 원본 기록기를 작성해 합성 시각과 각기 독립된 임시 SQLite에서 두 회 기록했다. 최초 66건에서 과거 창/빈 입력/attach 오류/고정 설정을 더해 최종 75건으로 확장했다. 원본을 고치지 않았다.
4. Rust 반환뿐 아니라 다섯 표의 JSON TEXT를 비교했다. 확장 사례에서 이전 이력 뒤 빈 봉에 대해 원본이 `list index out of range`로 실패하는 차이를 발견해 Result 오류·무쓰기로 맞췄다. 수치 허용오차를 넓히지 않았다.
5. 설정 고정 API, `Prepared`의 원 저장소 결속, 16스레드 게시, 재사용 무쓰기, 실패 뒤 재시도 시험을 추가했다. attach는 수평선만 연결하고 실패 때 원래 차트를 보존한다.
6. 최종 Cargo 시험 함수 4개, 75개 원본 단계 전체 반환/저장 바이트 대조, fmt·clippy·문서 검사를 통과했다. 빈 홈/CWD와 Python이 없는 PATH에서도 빌드된 시험 실행 파일 3개가 통과했다.
7. 공식 `rust-anything gate`는 생성 bridge 메타데이터가 없어 종료 2였다. 독립 라이브러리의 직접 Cargo 검증과 구분해 남겼다. 제품 소스는 573줄이며 이 변경만으로 전체 줄 수 감축을 주장하지 않는다.

변경 범위는 이 디렉터리뿐이다. 루트 문서·Cargo와 원본·다른 크레이트는 수정하지 않았으므로 상위는 본 기록을 읽고 통합 STATUS/WORKLOG에 필요한 요약만 기록할 수 있다. 실제 DB·홈·시세·계좌·사용자 설정·상주 포트·동결자료·설치·배포는 건드리지 않았다.

## 2026-12-03 — 네 계열 단일 게시 경로

1. 원본 `pattern_service.evaluate`/`attach`와 `horizontal_patterns`·`flag_patterns`·`triangle_patterns`·`structure_patterns`, `pattern_profiles`·`pattern_math`·`pattern_window`·`market_store`를 조사했다. 계열별로 지원(코인·지수·주기·비코인 분봉 연속성), 설정 사용 여부, 저장 키·규칙 버전, provisional/cutoff/자격, 사건·근거·추적·트랜잭션, `recentEvents`, 재조정 웜업(horizontal 21, flag 17/54, triangle 14/74, structure 18/60)이 어떻게 다른지 표로 고정했다.
2. 기존 `HorizontalPublisher`의 75건 계약을 깨지 않도록 `PatternPublisher`를 같은 타입 이름의 별칭으로 두고 `new`는 수평선 전용, `with_engines`는 `AnalyzeFamily = fn(&Value, JsonParams<'_>) -> Result<Value, String>` 세 개를 필수로 받게 했다. `evaluate_family*`·`prepare_family*`·`attach_features`를 추가하고 `Prepared`에 계열을 넣어 `publish` 한 곳에서 재조정한다. 새 엔진 파일·락은 직접 의존하지 않았다.
3. 실제 원본으로 기존 75건 파일을 건드리지 않는 별도 가족 기록기(`oracle/record_families.py`)를 작성했다. 수평선 7건, 계열별 초기·재사용·새 수집 시각·원천 정정·정정 재사용·잠정·비적격·설정 무시·미지원·H4·attach·오류, 코인·분봉 연속성·공유 캐시·네 필드 사례를 합쳐 51건을 두 번 실행했다. 두 실행 SHA-256이 같아 한 파일만 저장했고 보고서에 두 번째 해시를 남겼다.
4. 옛 API 75건과 새 수평선 경로 75건을 각각 재생해 반환·다섯 표가 같음을 확인했다. 가족 기록 중 실제 Rust 수평선 엔진 또는 엔진 없는 지원/비활성 분기로 재생 가능한 16건도 반환·표까지 대조했고, 계열 엔진이 필요한 35건은 명시적으로 건너뛰었다.
5. 세 엔진이 아직 빌드 불가(`flag-patterns`는 `pattern-profiles` 부재, triangle/structure는 준비 중)임을 확인했다. 따라서 `flag`·`triangle`·`structure`는 함수 포인터 대체 주입으로 게시·조정·재사용·세션/잠정·오류 분류만 시험했고, 결과에 `engineSeen` 표식을 남겨 실제 계산 증거와 분리했다. 원본 51건은 엔진이 들어올 때 쓸 기준선이다.
6. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, 시험 함수 11개, 문서 경고 금지, 기존 앱 `chart-assistant` 컴파일을 통과했다. 빈 홈·CWD·`PATH=/nonexistent`에서 시험 실행 파일 4개가 통과했고 홈·CWD는 비어 있었다.
7. `pattern-api`의 기존 의존 변경 때문에 `pattern-publish/Cargo.lock`을 오프라인에서 한 번 갱신하고 `chart-market-universe` 경로 의존을 추가했다. 다른 단위의 파일·락·원본·개인 자료·실제 DB/홈·포트·설치/배포는 변경하지 않았다. 공식 `rust-anything gate`는 여전히 bridge 메타데이터 부재로 종료 2이며 통과로 세지 않는다.
