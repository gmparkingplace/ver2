# 현재 상태

2026-12-03: 수평선 75건 계약을 유지한 채 네 계열 단일 게시 경로를 추가했다. 독립 `[workspace]`이며 다른 크레이트·원본은 수정하지 않았다.

- 기존 `HorizontalPublisher::new`·`evaluate`·`prepare`·`publish`·`attach`는 시그니처와 동작이 그대로다. 원본 독립 두 회 75건과 Rust 75/75 반환 JSON 바이트·단계별 다섯 표 JSON TEXT가 일치한다.
- 새 `PatternPublisher::with_engines(FamilyEngines)`가 `horizontal`·`flag`·`triangle`·`structure`를 같은 준비·사건 조정·근거·재사용 경로로 처리한다. `attach_features(Features, shared_cache)`는 네 필드를 붙인다.
- 계열 차이를 반영했다. 수평선만 설정을 읽고 키에 해시를 넣으며, 나머지는 설정·`levels_override` 무시, 계열별 규칙 버전과 재조정 웜업(17/54, 14/74, 18/60)을 쓴다. 미주입 계열은 `engine-unavailable`이며 가짜 성공이 없다.
- 실제 원본 가족 기록 51건을 두 번 실행해 동일함을 확인했다(`oracle/families-report.json`, 두 실행 SHA-256 동일). 그중 수평선·설정 행·미지원·공유 캐시 비활성 16건은 실제 Rust 수평선 엔진 또는 엔진 없는 분기로 반환·표까지 재생했고, 계열 엔진이 필요한 35건은 건너뛰었다.
- 시험 함수 11개 통과: 동시성 1, 원본 75건 옛 API 1 + 새 수평선 경로 1 + 장애 2, 가족·대체 주입 6. `flag`·`triangle`·`structure`의 실제 Rust 계산은 세 엔진이 아직 연결되지 않아 **미검증**이며, 대체 주입 시험과 구분한다.
- fmt·clippy 경고 금지·시험·문서 경고 금지 모두 통과. 빈 홈/CWD·빈 PATH에서 Rust 시험 실행 파일 4개 통과. 기존 앱 `chart-assistant`도 옛 API로 컴파일된다.
- `pattern-publish/Cargo.lock`은 `pattern-api`의 기존 의존 변경을 반영하려고 오프라인에서 한 번 갱신했고, `chart-market-universe` 경로 의존을 추가했다. 다른 단위의 파일·락은 건드리지 않았다.
- `rust-anything gate`는 bridge 메타데이터 부재로 실행 불가(종료 2), 통과로 세지 않는다.
- HTTP·작업 큐·공급처·UI 통합과 세 엔진의 실제 연결은 미포함. 상위는 저장소당 게시자 하나를 공유하고 고정 설정을 `*_with_levels`로 전달한다.

[README](<README.md>) · [API](<API.md>) · [검산 및 남은 차이](<verification/VERIFICATION.md>) · [Cargo 실제 출력](<verification/cargo.log>)
