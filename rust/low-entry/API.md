# 저점 판단 Rust API

패키지 `chart-low-entry`, 라이브러리 `chart_low_entry`. 독립 `[workspace]`이며 상위 구성은 변경하지 않습니다. 제품에서 Python·Node·JS 실행을 하지 않습니다.

```rust
pub fn foundation(input: &serde_json::Value) -> serde_json::Value;
pub fn analyze(input: &serde_json::Value) -> serde_json::Value;
pub fn evaluate(input: &serde_json::Value) -> serde_json::Value;
pub fn describe(structure: &serde_json::Value, parameters: &serde_json::Value) -> serde_json::Value;
pub struct LowCache { /* 비공개 */ }
impl LowCache {
    pub fn new(limit: usize) -> Self;
    pub fn analyze(&mut self, input: &serde_json::Value) -> serde_json::Value;
    pub fn clear(&mut self);
    pub fn stats(&self) -> serde_json::Value;
}
pub struct LowContext { /* 비공개 */ }
impl LowContext {
    pub fn new() -> Self;
    pub fn evaluate(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, String>;
    pub fn panel(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, String>;
    pub fn entry_context(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, String>;
    pub fn chart_decision(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, String>;
}
pub fn low(frames: &serde_json::Value, options: &serde_json::Value) -> Result<serde_json::Value, String>;
pub fn read_cache(path: &std::path::Path) -> Result<serde_json::Value, String>;
```

- `foundation`/`analyze`: 원본 `LowStructureModel.analyze`/`LowStructureRules.analyze` 객체 입력과 전체 객체 출력. `symbol,timeframe,candles,observedThrough,confirmedThrough,params,version`을 받습니다.
- `evaluate`: 원본 `LowEntryModel.evaluate`의 `{analysis,selected,timing,historical,provisional}`. 순서·중복 제거·한글 문구·무효 근거를 보존합니다.
- 화면 변형 1 `LowContext::evaluate`: `{frame,index,symbol,tf,historical,selected,maxAtr,quote,lastError,enabled,now}` → `{analysis,decision,timing}`. `now`는 밀리초로 호출자가 전달합니다. 봉이 없으면 `null`입니다.
- 화면 변형 2 `LowContext::panel`: 같은 입력과 `choice`를 받아 원본 표시판의 `current()` 구조를 반환합니다. 선택 구조·수동 선택·최근 3개월·원천 정정이 포함됩니다. 그림용 함수는 `visible`, `choose`, `geometry`, `markers`로 공개합니다.
- `LowContext::entry_context`: 원본 `evaluateEntryContext`의 저점 분기입니다. `lowSelected`를 선택 배열로 사용하며 `settingsId`, `dataRevision`, 조건이 완전히 맞는 검색 `decisionIdentity`를 보존합니다.
- `LowContext::chart_decision`: 같은 전략군 어댑터의 차트 변형입니다. `observationAsOf`가 있으면 `observationBasis`만 덮고 실제 `basis`는 보존합니다.
- `low`: 읽어 온 단일 프레임/배열/`{frames:[...]}`과 `{symbol,tf,asOf,maxAtr,strategy,now,detail}`. `chartctl low`의 JSON 배열을 반환합니다. `strategy=R|H|both`, `maxAtr=0.25|0.5|1`; `asOf` 기본은 `latest`입니다. `now`는 고정 밀리초 또는 ISO 문자열입니다. 저장소 접근은 `read_cache`가 별도로 맡습니다.
- `read_cache`: SQLite `entries`에서 원본과 같은 공급처/주기/최신 수집시각 선택. 읽기 전용이며 생성·수집하지 않습니다.
- 오류는 `Result::Err`이며 원본 계산 오류 문구를 유지합니다. JSON으로 표현할 수 없는 JavaScript `undefined`, `NaN`, `Infinity`, `bigint`는 제품 JSON 입구에 들어올 수 없습니다. 누락 필드와 `null`은 구별합니다.

최종 검산: 원본 두 번 고정 1,593/1,593 전체 깊은 일치, 원래 명령 54/54, 네이티브 시험 16개 및 오프라인 엄격 정적 검사 통과. 범위와 미확인 조건은 [검산 보고](verification/REPORT.md)를 참고합니다. 상위 앱 통합 완료를 뜻하지 않습니다.
