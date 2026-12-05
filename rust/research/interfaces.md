# 이식 중인 단위의 접점

## 저장 자료 HTTP

검산 기준은 [응답 원문](../verification/offline-http/wire-contract.json), [요청](../verification/offline-http/inputs.jsonl), [오류 페이지](../app-cases/http/package-post.body)다. 원본을 채집한 환경의 `Server` 헤더 값은 `SimpleHTTP/0.6 Python/3.14.4`였다. 이는 원본의 호환 식별 문자열이지, 새 서버에서 Python을 실행해도 된다는 뜻이 아니다. 비교에서 빼는 변동 헤더는 `Date`뿐이다. [전체 원본 재생](../app-cases/replay-report.md)은 Rust 서버나 전체 앱의 검사 성적이 아니다.

## 직접 호출하는 명령

- `chart-assistant sector|entry|observe`: JSONL을 같은 프로세스 안의 라이브러리에 전달한다.
- `chart-assistant serve --offline [--port N]`: 개발용 오프라인 서버 입구. 포트 0이나 생략 시 운영 포트가 아닌 빈 루프백 포트에 묶는다. 연구 서비스와 브라우저를 자동으로 띄우지 않는다. 20개 원본 사례를 새 실행 파일에 재생해 20/20이었다. 현 단계는 실제 차트 화면을 제공하지 않는다.
- `chart_market_store::read_snapshot(path: &Path, provider: &str, symbol: &str, timeframe: &str) -> Result<Option<Value>, StoreError>`와 `snapshot_key`를 저장소의 조회 접점으로 삼는다. 내장 호환 지문은 `19d78485acc29f2f`다. 파일이 없을 때 새 DB를 만들지 않는다.
- `chart_observation_core::observe(&Value) -> Result<Value,String>`이 관찰의 직접 호출 접점이다. `ctx.format="chart"`는 화면의 가격·주기 단위, `"model"`은 원본 모형의 기본 단위를 뜻한다. 필드 순서와 숫자 표기가 필요한 경우 `observe_model()?.to_js_json()`을 쓴다.
- `chartctl vp`에서 쓰는 라이브러리는 `chart-volume-profile`의 `chart_volume_profile::payload(lookup: &serde_json::Value, code: &str, as_of: Option<&str>, js_origin: Option<&str>) -> Result<Payload, Error>`다. `build_at(&[Value], usize)`와 `Payload::to_js_json()`도 제공한다. 원본 조회의 첫 날짜 일치 규칙을 유지한다. `jsOrigin`은 현재 계산기의 실체가 아니라 **호환용 종전 배치 식별자**만 명시적으로 쓴다(프로젝트 트리 `repo-tree`, 설치본은 원래 제공하던 정적 경로). 파일이나 서버에서 스크립트를 내려받아 기원을 꾸며내지 않는다. 디렉터리에 Node·Python·JS를 함께 설치하지 않는다.
- 공통 시각 판정은 `chart_entry_core::timing::assess(&serde_json::Value) -> Value`로 공개했다. 저점과 추세가 같은 시장 경계 규칙을 쓴다. `market-store`는 상위 Cargo 작업공간에 등록했다.
- 교차 검산 분담: 서버 담당은 `rust/verification/tab-flow/`에서 `verification/offline-http/offline_server.py`와 `verify.py::stage`를 재사용해 원본의 탭 등록·명령·응답 동적 흐름을 두 번, 새 실행기와 한 번 대조한다. `app/tests/offline_flow.rs`의 원본 20개 원문·헤더 검사는 실행기 담당이 맡는다. 숫자 직렬화는 `format!("{f:?}")`가 Python과 반올림 동률에서 다르다. `chartctl/src/json.rs::float_text`의 `ryu` 사용과 `-0.0`, `1e-05`, 큰 정수, DEL(U+007F)을 함께 확인한다. 새로운 기대를 후보 응답으로 만들지 않는다.
- `chartctl low`는 저점 구조·판단을 직접 계산하기 전까지 전환 불가다. Rust가 구 런타임을 호출하는 대체 경로는 두지 않는다.
