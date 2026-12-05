# 저장 패턴 원본 검산과 제품 실행의 구분

- 개발용 기본 경로 `rust/target/debug/chart-assistant`, `rust/target/debug/chartctl`에 두 실행 파일을 함께 다시 빌드한다. `chart-assistant serve --help`에 `--pattern-db`가 나온 뒤 사용한다. 최적화 빌드는 리드가 별도 임시 폴더에서 교차 검산한다.
- 준비 완료 표준출력은 `http://127.0.0.1:<포트>` 한 줄이다. 서버 버전 헤더는 호환을 위해 `SimpleHTTP/0.6 Python/3.14.4`를 유지한다. Python을 실행한다는 뜻이 아니다. 세션은 32바이트 난수의 43자 base64url이고 `readAt`은 UTC `+00:00`이며 초 미만이 있으면 여섯 자리, 없으면 소수점이 없다.
- 고정 원본 시계와 실제 제품 시계가 다르면 `0..=90초`에 들어가는지 자체가 달라진다. 그 결과 생긴 상태 차이를 지우지 않는다. 기록 그대로 비교하는 검산은 개발 전용 예제 `fixed_clock`에 원본 시각을 전달해 같은 `PatternApi::with_runtime`와 HTTP 처리기를 실행한다. 실제 제품에서는 가짜 시각/토큰을 받는 환경 설정·옵션이 없다. 실제 실행 파일에서는 같은 요청 직전 상대 시각을 넣은 별도 합성 DB(또는 시간에 무관한 오래된 결과)를 쓴다. 경계가 바로 바뀌는 0초·90초 포함 여부는 고정 시계 실행과 단위 시험에서만 정확히 검산한다.
- 고정 시계용 실행 파일: `rust/target/debug/examples/fixed_clock /합성/절대.sqlite horizontal,flag,triangle,structure 2026-12-03T12:00:00+00:00 시험토큰`. 기능을 모두 끌 때는 두 번째 인자 `none`. 포트는 0 고정. 예제 빌드: `CARGO_TARGET_DIR="$PWD/rust/target" cargo build --offline --locked --manifest-path rust/Cargo.toml -p chart-pattern-api --example fixed_clock`. [실제 최적화판 왕복 시험](tests/process_flow.py)은 별도로 통과했다.
- `--offline`의 전체 `/api/*` 503과 명시 DB 모드의 설정 초기값(모두 꺼짐)은 서로 다른 운영 모드다. 원본 캐시 꺼짐 사례는 캐시 켬 사례로 재분류하지 않는다. 비교하지 못한 경로는 별도로 표시한다.
