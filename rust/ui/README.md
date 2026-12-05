# chart-ui — 비교용 화면(Rust→WebAssembly) 1~8j단계

이 화면은 `chart-assistant serve --wasm-preview` 및 독립 오프라인 비교 경로에서만 쓴다. 기본 `--ui`는 [원본 TradingView 화면](../verification/embedded-ui/README.md)이다.

차트 보조기의 **화면 껍데기·패널 표시·차트 연결**을 Rust로 옮긴 독립 crate다.
계산은 새로 만들지 않는다. 표시할 진입·관찰 판정은 이미 원본과 대조된
`chart-entry-core`·`chart-observation-core` 출력을 그대로 쓰고, 차트 캔버스는
동결된 `chart-renderer`의 공개 API를 호출한다.

- 독립 `[workspace]`, `crate-type = ["cdylib", "rlib"]`.
- 이 디렉터리 밖은 수정하지 않는다. `chart-renderer`·`chart-entry-core`·
  `chart-observation-core`는 **경로 의존(rlib)으로 재사용만** 한다.
- 원본은 `results/dashboard/chart-first.html`(2,446줄 인라인 JS)과 그 CSS다.
  화면 문구·숫자 표기의 원본 대조 범위와 한계는 [VERIFICATION.md](VERIFICATION.md)에 있다.

## 1. 이 단계에서 한 것 / 하지 않은 것

한 것

1. 페이지 셸: 헤더(종목·가격·자료 기준일·전략 선택), 툴바(주기·표시 설정·도움말),
   차트 영역(`#chartWrap` > `#chart` 캔버스), 우측·하단 패널, 상세(`#evDetail`),
   도움말·설정 모달. `chart-first.html`의 주요 섹션·id를 그대로 재현했다.
2. 차트 연결: `chart_renderer::web::render(canvas, frame_json, view_json)` 호출.
   주기·종목·전략 변경은 Rust가 상태를 바꾸고 view 입력(`markStrategy`·`showMarks`·
   `showLines`)을 만들어 다시 그린다. 확대·이동·크로스헤어·키보드는 렌더러의
   Rust 코드가 처리한다(이 crate는 재구현하지 않는다).
3. 진입·종합판단 패널(`entryPanel`)과 판단 근거 카드(`cards`): 검증된
   `chart-entry-core::contract`·`chart-observation-core::observe_model` 출력을
   **문자열·숫자 표기 변형 없이** 슬롯에 넣는다. 표시 조합 함수는 원본 같은 이름의
   함수(`fmtP`·`fmtEv`·`opWord`·`resultWord`·`cardOne`)를 Rust로 옮긴 것이다.
4. 고정 공개 자료: `results/dashboard/data.js`의 공개 내장 실험(`exp008`)에서
   종목 두 개(`005930.KS`, `AAPL`)의 일봉·주봉 마지막 160봉을 검증된
   `chart-entry-core::producer::produce`로 만든 프레임. 서버·공급처 호출 없음.
5. **2단계 지표 패널**: `indicatorPanel`·`indicatorReadout`·`indicatorComponents`·
   `indicatorBody`·`indicatorChart`. RSI·ATR·거래량은 `chart-entry-core::produce`의
   `state`·봉 출력을 원본 표기·자릿수 그대로 표시한다. MACD/OBV는 Rust 이식이
   없으므로 **미이식**으로 정직하게 표시한다(원본 JS 계산을 화면용으로 새로 만들지 않음).
   `indicatorChart`는 같은 검증 시계열을 Rust 캔버스로 그린다(원본 lightweight-charts와
   픽셀 동일 주장 없음).
6. **2단계 매물대 패널**: `chart-volume-profile`(원본 JS 97건 대조)을 wasm에서 직접
   호출해 summary·basis·12구간 행(가격 구간·share·누적 거래량·peak)을 원본 문구·
   자릿수 그대로 표시한다.
7. **2단계 저점 구조 패널**: `lowStructureStatus`·`lowStructureFacts`·
   `lowStructureEvidence`·`lowStructureNote`·`lowStructureSource`. `chart-low-entry`
   (원본 1,593건 대조)는 `rusqlite(bundled)` 의존 때문에 wasm에 넣을 수 없어,
   **네이티브 생성기가 `LowContext::panel`·`describe` 출력을 고정 자료에 담고 wasm은
   표시만** 한다(계산 재작성 없음, 아래 2.4절).
8. **2단계 종합판단**: `verdict.js`의 라벨 매핑(관망·홀드·매수·매도·판단 보류,
   시장 위험 하향, 매도 근거 문구)을 Rust로 옮겼다. 원본 페이지 `Verdict.verdictFor`를
   페이지 재로드 2회로 기록해 고정한 문구표와 **허용오차 0**으로 대조한다.
9. **3단계 패턴 패널**: 고정 합성 `/api/patterns` 응답(`stage3-fixtures.json`)으로
   상태·수평 기준선 카드·최근 사건·이력을 원본 `pattern-panel.js`의 labels/names와
   `PatternWindow` 3개월·이벤트 순서 그대로 표시한다. 차트 오버레이는 **렌더러 공개
   `frame_json.overlays` 스키마**(polyline/polygon)로 전달하고 렌더러가 픽셀로 변환한다.
   원본 `pattern-overlay.js`의 20px hatch는 렌더러 공개 스키마(`polygon.hatch`)로
   전달한다(색·간격·각도·굵기·투명도). 원본 SVG와 위상·AA 차이로 **픽셀 동일은 주장하지
   않는다**.
10. **3단계 구조 근거 패널**: 고정 합성 `structureEvidenceV2` 응답으로 상태·구조 선택·
   4줄 카드(구간·목선·확인/무효·거래량/선행/깊이)와 사건 이력을 원본
   `structure-evidence-panel.js` 표시 규칙 그대로 표시한다.
11. **3단계 모니터 패널**: 고정 합성 `/api/monitor/status`·`/api/monitor/events`
   응답으로 상태 요약·행(rowLabel)·발생 기록을 표시한다. **제어(시작/일시정지)는
   호출하지 않는다**(세션 토큰 필요).
12. **3단계 도움말·설정 문구**: 원본 `helpDlg`(TERMS)·`chartTerms`·`breakoutHelp`
   문구를 `src/help_text.rs`로 옮겨 표시한다. 표시 설정(기준선·신호·지표·전략)은
   Rust 상태로 유지된다.
13. **섹터 v2는 이번 화면에 미이식**: `sector-explorer v2` catalog/overview/node
   검증과 탐색 DOM 전체가 커서 표시하지 않고 "미이식(4단계 후보)"을 정직하게 적는다.
   가짜 표시·새 계산을 만들지 않았다.
14. 빌드·검증: `build-wasm.sh`(버전 고정·`--locked`·`--check-repro`·
   `--check-fixture`), 헤드리스 Firefox 시나리오 A~AA **258검사**, 네이티브 시험 **58개**,
   2단계 원본 페이지 오라클 대조 **170검사**, 3단계 원본 모듈 오라클 대조 **22검사**,
   4단계 원본 저장 형식 오라클 대조 **6검사**, **7단계 섹터 표시 계약 68검사**,
   **8a 스크리너 모델 오라클 97검사**, **8b 스크리너 패널 DOM 4상태 4검사**,
   **6단계 실제 Rust 서버 E2E 12검사**, **내장 UI 자산 23검사**,
   **8c 14종목 내장 자료 15검사**, **8d 연구 표시 5검사**, **8e 일봉 받기 11검사**,
   **오버레이 hatch 픽셀 단언**.
15. **4단계 관심목록**: 원본 `watchlist.js`의 저장 계약(`cf_watchlists_v1`,
   `{version:1, activeGroupId, groups:[{id,name,symbols:[{symbol,name}]}]}`, 중복·
   깨진 JSON 검증, 깨지면 덮어쓰지 않음)을 Rust 상태 + `localStorage`로 옮겼다.
   원본 페이지 2회 실행(그룹 id 결정적 치환)으로 저장 원문을 기록하고, 키 순서·구조·
   문자열을 0 비교한다. 종목별 조회·판단 상태는 서버 연결이 없어 "조회 미연결"로 표시.
16. **4단계 실시간 표시**: `EventSource("api/toss/stream?code=…")` 구독, `{kind:"status"}`
   / `{kind:"quote"|"trade",price,timestamp[,cached]}` 파싱, **15초 신선도 규칙**
   (`trade && !cached && state=="subscribed" && 0<=now-timestamp<15000`), 만료 단발
   재렌더, 종목 변경 시 close, 오류 시 재연결 상태. 실제 토스가 없어 기본은
   "실시간 미연결 · 서버 없음"이며, **모의 SSE 서버**로 수신·오래된 timestamp 거부·
   15초 만료·재연결·종목 변경 정리를 시험한다.
17. **4단계 연구(부분)**: `--research-db`가 없는 이 화면은 원본 `research-panel.js`와
   같은 불가 문구만 표시한다(연결 시 summary/metrics/analysis 표시는 미이식).
18. **4단계 미이식**: 섹터 v2 탐색(목록·개요·상세), 스크리너(`/api/screener/frames`·
   `/api/search`), 연구 연결 화면은 이번 턴에 원본 표시 계약 2회 기록·0 비교를
   끝내지 못해 **미이식(다음 단계)**으로 정직 표시한다. 가짜 데이터는 없다.
19. **5단계(축소) 모드 분기·fetch·차트**: `http(s)://`면 `/api/universe`로 서버를
   확인해 `/api/lookup?code=`·`/api/intraday?code=&tf=` 응답의 candles(weekly·
   monthly 포함)를 차트에 그린다. `file://`이거나 503 `{"kind":"offline"}`·서버 없음이면
   원본처럼 **내장 자료 폴백**으로 돌아가되 "서버 오프라인/서버 미연결 · 내장 자료 표시
   중"을 **명시 표시**한다(성공 위장 없음). 오류 봉투의
   `error/kind/upstreamStatus/retryAt/lastSuccessAt/stale`와 상태 코드를 표시하고,
   429는 `Retry-After`를 안내한다. 서버 응답의 `entry`/`decision`/`observation`이 있으면
   진입·종합판단 최소 문구만 매핑하고, 없으면 "미이식"을 표시한다(패널 완전 매핑은
   다음 단계).
20. **5단계 하네스**: 시험 정적 서버가 `/api/universe`(기본 503 offline)·`/api/lookup`·
   `/api/intraday` 고정 응답 라우트를 제공한다(제품 코드에 테스트 분기 없음). 헤드리스
   시나리오 M이 폴백·로딩→완료·서버 차트·오류 봉투·429 Retry-After·H4 fetch·복원을
   검사한다.
21. **6단계 실제 Rust 서버 E2E**: `rust/verification/composed-server/results-original-07/
   seed-1.sqlite3`를 **임시 폴더로 복사**하고 `rust/app/examples/shared_clock`(고정 시계
   `2026-12-04T00:00:00Z`, 카탈로그 `-`, provider `yfinance`, features `none`)을 띄워,
   same-origin 프록시(정적 페이지 + `/api/*` → shared 서버)로 페이지를 헤드리스에서 연다.
   seed의 AEHR 일봉(64봉)이 실제 `/api/lookup` 200 응답의 봉으로 차트에 그려지는지,
   없는 심볼은 오류 봉투로 표시되는지, 서버 종료 후 재조회는 내장 자료 폴백으로
   전환되는지 검사한다. seed 원본 폴더·사용자 DB·실제 Yahoo는 쓰지 않고, 임시 폴더는
   검증 후 정리한다. (`verification/e2e-shared.py`, 12검사)
26. **8c 14종목 내장 자료(file://)**: `data.js`의 공개 내장 `exp008` 14종목
   (005930.KS·000660.KS·AAPL·NVDA·SATL·^KS11·^KQ11·QQQ·SPY·069500.KS·091160.KS·XLK·
   IWM·ITA)의 일봉·주봉 마지막 160봉을 fixture로 생성하고, 종목 선택으로 14종목 각각의
   차트·패널 슬롯을 표시한다. 원본 내장 자료와 종목·봉 수·기준일 일치, 종목/주기 전환을
   네이티브·헤드리스 **U검사(15)** 로 확인했다. wasm 크기는 2,187,850 → **6,013,904 B**로
   증가(fixture 4.4MB 내장)했으며 재현성 검사를 통과했다. 2단계 원본 오라클도 14종목으로
   확장(894검사)했고, 8종목의 `lowStructureNote`에 원본 브라우저 캐시 revision 표시
   `원천 정정 · 재계산`이 붙는 provenance 차이는 미이식으로 문서에 기록했다.
27. **8c 연구 화면(연결 시)**: **미이식**. `research-panel.js`(842줄)의 summary/metrics/
   analysis 표시 계약 2회 기록·0 비교를 끝내지 못했고, shared seed에도 연구 서비스가 없어
   실서버 E2E를 만들 수 없다. 현재는 `--research-db` 미연결과 같은 원본 불가 문구만
   표시하며, 연결 시 표시는 다음 단계로 미룬다(가짜 데이터 없음).
25. **8b 스크리너 패널 표시**: 원본 `screener-panel.js`의 행(종목·이름·가격·등락 대신
   확정 종가·거래량 배수·기준일·상태/사유·액션)·헤더 요약(`#scStatus`)·`#scViews` 카운트·
   정렬(volumeRatio desc 기본, 클릭 토글)·필터·빈/오류/미연결 문구를 Rust
   `src/screener_panel.rs`로 옮겼다. 판정은 8a 모델, 전략 판정은 검증된
   `chart-entry-core`(원본 EntryModel 경계)로 연결해 **가짜 스텁 없이** 행을 만든다.
   원본 페이지를 `#openScreener` 클릭→`#scSearch` 제출·`window.fetch` 고정 응답으로
   구동해 정상 8행/빈/오류 503/미연결 4상태 DOM을 **2회 기록(바이트 동일)**하고
   허용오차 0(4검사, 상태별 deep 비교)으로 대조했다. 버튼 동작(차트 보기/일봉 받기)·
   가상 스크롤(8종목 1페이지)·포커스는 미이식이다.
24. **8a 스크리너 모델 이식**: `screener-model.js`(456줄)의 판정 계약을 Rust
   `src/screener_model.rs`로 옮겼다. 입력 고정(스크리너 8종목·프레임/행·필터·설정),
   `evaluateEntry`는 사례별 고정 스텁, `now`는 고정 epoch로 치환하고 원본 모듈을 Node로
   **2회 실행**해 28사례·정렬 8·뷰 카운트·설정 기대값을 기록했다. Rust 기대값과
   **97검사 불일치 0**(키 순서·정수/실수·문구 비교). 패널 행 렌더는 8b에서 이식했고,
   행 액션 버튼 동작·가상 스크롤·포커스 이동은 미이식이다.
23. **7단계 섹터 v2 패널**: `/api/sector-explorer/v2/catalog|overview|node` 응답을
   원본 `sector-explorer.js` 표시 계약으로 이식했다. 목록(ETF·섹터명·등록 수·상태·
   5거래일/IWM 대비·기준선·`확인 n/11`), 노드 상세(빵부스러기·제목·기준·멤버 지표·
   자식 업종·ETF 상태/지표)를 표시한다. 원본 페이지를 2회 로드해 `window.fetch`만
   고정 응답으로 치환하고 `detectServer()/SectorExplorer.detail()/renderDetail()`를
   실행한 기록과 **허용오차 0(68검사)**으로 대조한다. 자동 갱신·감시 상태·업종
   펼치기/검색·준비 동작·복기 차트는 미이식이다.
22. **6단계 내장 UI 자산**: `python3 -B tools/embed-ui.py`로 `rust/ui-assets`를
   재생성하고, `chart-assistant serve --offline --wasm-preview`에서 제공하는 자산이
   `rust/ui/web`과 바이트 단위로 같은지 확인한다(`verification/verify-ui-assets.py`).

하지 않은 것(2단계 이후)

- 주봉·4시간·월봉의 지표·매물대·저점·종합판단 패널. 검증된 legacy 진입 계약은
  일봉만 받고, 고정 저점 패널 출력도 일봉만 담았다. 다른 주기는 "미연결/자료 없음"을
  정직하게 표시하고 일봉 판정으로 바꿔 넣지 않는다.
- **MACD·OBV**: 원본은 `technical-indicators.js`가 계산하지만 Rust 이식이 없다.
  화면은 "미이식 · Rust 이식 없음"을 표시하고 원본 JS 계산을 새로 만들지 않는다.
- **가격 지표 패널(EMA·WMA·볼린저·돈치안·SMA120/200)과 가격 구간(갭·지지저항)**:
  Rust 이식 crate가 없어 "미이식"으로 표시한다. 다음 이식 대상이다.
- 저점 구조·패턴·관심 목록·서버 감시·AI 연구, 실제 서버/SSE 연결. 껍데기와
  "미연결" 상태 문구만 있다.
- `chart-calc-core`(지표표·SVG 좌표 계산)는 진입·관찰 판정 출력에 포함되지 않아
  이 단계에서 연결하지 않았다. 검증된 crate로 남아 있으며 지표·가격지표 패널을
  옮기는 단계에서 쓸 대상이다(새 계산을 만들지 않는다는 원칙).
- 도움말 용어 사전 전체, 다중 전략 체크박스·AND/OR·`maxAtr` 선택 UI, 모바일 화면.

## 2. 공개 API·계약

### 2.1 wasm export (생성 글루가 노출하는 이름)

이 crate가 직접 정의하는 것:

| 이름 | 용도 |
|---|---|
| `ui_state_json()` | 현재 화면 상태 JSON(종목·주기·전략·봉 유무·패널 수·오류 수) |
| `ui_panels_json()` | Rust가 만든 현재 패널 슬롯·카드 JSON(없으면 `null`) |
| `ui_errors_json()` | Rust가 수집한 오류 목록 |

`#[wasm_bindgen(start)]`는 `ui_start`이며, 화면 구성은 0ms 지연 콜백에서 한다.
렌더러의 start가 먼저 실행될 수도, 나중에 실행될 수도 있기 때문이다(측정: 이
환경에서는 ui start가 먼저 실행됐다). 지연 콜백에서 `window.__chartRenderer`
설치를 확인한 뒤 첫 렌더를 하므로 렌더러의 캔버스·이벤트 리스너를 덮어쓰지 않는다.

`chart-renderer`가 같은 모듈에 노출하는 공개 함수(동결 API, 재구현하지 않음):
`render(canvas_id, frame_json, view_json)`, `redraw()`, `reset_view()`,
`state_json()`, `scene_json()`, `view_json()`.

### 2.2 페이지 계약

- `web/index.html`은 손으로 작성한 껍데기 + CSS 링크 + 아래 한 줄뿐이다.
  ```html
  <script type="module">import init from './pkg/ui.js'; init();</script>
  ```
- 캔버스는 `id="chart"`이고 렌더러 start가 이 요소를 찾는다.
- 패널 슬롯 id는 `entryTitle`·`entryReason`·`entrySetup`·`entryBasis`·`entryRisk`·
  `entryDataStatus`·`entryDataDetails`·`cardsHead`·`cards`·`obsMeta`·`obsT`·`obsR`·
  `obsN`·`statusLine`·`reasonLine`·`nextLine`·`symTitle`·`basisLine`·`evDetail`.
  `entryBasis`는 이 단계에서 새로 만든 슬롯이다(원본은 `entrySetup` 한 줄에 섞었다).
- Rust가 쓰는 진단 전역(제품 동작에는 쓰지 않음): `__chartUiState`,
  `__chartUiPanels`, `__chartUiErrors`, `__uiErrors`, `__uiStartSawRenderer`.
- 관찰·오류 수집(`window.onerror`, `unhandledrejection`)도 Rust가 등록한다.
  페이지에 손으로 쓴 업무 로직 JS는 없다(정적 검사: 페이지 모듈 1개,
  `web/`의 제품 `.js` 파일 0개 — 자세한 근거는 VERIFICATION.md 6절).

### 2.3 재사용 경계(수정 금지)

| crate | 쓰는 것 |
|---|---|
| `chart-renderer` (동결) | `web::{render,redraw,state_json,scene_json,view_json,reset_view}`와 view 입력 계약 |
| `chart-entry-core` | `producer::produce`(고정 자료 생성), `contract`(일봉 진입 판정 — 화면 계산에 직접 호출) |
| `chart-observation-core` | `observe_model`·`source_version`·`intl_number`(관찰 판정·표시 숫자) |
| `chart-volume-profile` | `build`(매물대 12구간·share·peak — wasm에서 직접 호출) |
| `chart-renderer` 오버레이 | `frame_json.overlays`(polyline/polygon/box/segment) — 렌더러가 좌표를 픽셀로 변환, ui는 입력만 만든다 |
| `chart-low-entry` (네이티브 전용) | `LowContext::panel`·`describe` — 생성기가 고정 자료에 담고 wasm은 표시만 |
| `chart-calc-core` (네이티브 전용) | P5 지표표와 produce state의 교차 검산(시험 전용, 아래 2.4절) |

### 2.5 3단계 표시 경계·오라클

- **원본 페이지 DOM 오라클 불가**: 원본 페이지의 `S`·`curSym`은 전역 lexical
  `const`라 WebDriver execute에서 바꿀 수 없고 `patternAnalysis`/`structureEvidenceV2`는
  서버 응답으로만 붙는다. 그래서 3단계는 원본 **모듈을 수정 없이 Node로 두 번 실행**
  (`record-original-stage3.cjs`)해 `view`/`labels`/`names`/`rowLabel` 계약을 기록하고
  Rust 기대값과 허용오차 0으로 비교한다(`compare-stage3.py`, 22검사). DOM 문자열 조합
  (render)은 원본 소스를 그대로 옮긴 것이며 원본 DOM 오라클은 없음(미검증).
- **모니터 요약·사건 줄 문구**: 원본 `render()`가 아닌 원문 템플릿을 옮겼다. 행
  라벨(`rowLabel`)만 원본 모듈 오라클과 0 비교한다(미검증에 기록).
- **오버레이**: `frame_json.overlays`만 쓴다. 좌표는 렌더러가 변환(ui 픽셀 계산 0).
  잘못된 도형은 도형만 skip되고 `scene.overlaysSkipped`로 확인한다. hatch는
  `polygon.hatch`(색 필수, 간격 기본 20px·각도 45도)로 보내며, 잘못된 `hatch.color`는
  hatch만 무시하고 폴리곤은 유지한다(장면 `hatch:null`). 헤드리스가 오버레이 색(border/fill blend)·점선 on/off·skip 수·같은 입력
  2회 픽셀 해시 동일을 단언한다.

### 2.4 2단계 표시 경계(검증된 출력과 미이식)

- **저점 구조**: `chart-low-entry`가 `rusqlite(bundled)` 의존이라 wasm 링크가
  불가능하다. 화면에서 저점 계산을 재작성하지 않고, 네이티브 생성기
  (`examples/gen_fixtures.rs`)가 고정 입력(프레임·index·now·selected=R/H·maxAtr=0.5·
  enabled=true·choice=auto)으로 `LowContext::panel`과 `describe`를 실행해 그 출력을
  `fixture-data.json`의 `lowEntry`에 넣는다. wasm은 그 출력의 문자열·숫자·행 순서를
  원본 표시 규칙으로 조합만 한다. 재생성 명령은 `./build-wasm.sh --regen-fixture`.
- **calc-core 역할**: `chart-calc-core`(2,623/2,623 원본 대조)는 P2/P5 표·P3 좌표/SVG
  계산 crate로, 앱 지표 패널의 원본 소스(`produce` state + `technical-indicators.js`)와
  다르다. 그래서 화면 값은 `produce` 출력을 쓰고, calc-core P5는 네이티브 시험에서
  **반올림이 없는 신호 문자열(sigA/B/C/F)·날짜·평가 구간**을 produce state와
  허용오차 0으로 교차 검산한다. 수치 필드는 반올림 규칙이 다르다(produce는 CPython
  `round`, calc-core P5는 numpy `np_round`) — 고정 자료에서 관측한 차이는
  VERIFICATION.md 7절에 적었다. 이 차이를 0으로 맞추는 보정은 하지 않았다.
- **원본 페이지 오라클**: `verification/record-original-panels.py`가 원본
  `results/dashboard/chart-first.html`을 수정 없이 헤드리스로 띄워 패널 DOM 텍스트를
  기록한다. 페이지 재로드 2회로 바이트 동일을 먼저 확인하고, 그 기록을
  `verification/compare-panels.py`가 Rust 기대값과 허용오차 0으로 비교한다.
  치환 목록은 VERIFICATION.md 6절에 정확히 적었다(S의 autoRef·verdict fmtP·숨김
  지표 내부 텍스트 등).

## 3. 파일 구성

```
rust/ui/
  Cargo.toml / Cargo.lock        독립 workspace, 고정 의존성(wasm-bindgen 0.2.130)
  build-wasm.sh                  wasm 빌드 + 글루 생성(버전·인자·재현성 고정)
  verification/
    gen_fixtures.rs 예제          data.js → fixture-data.json·expected-panels.json
    fixture-data.json             고정 자료(생성물, 빌드 입력)
    expected-panels.json          화면 슬롯 기대값(생성물, 헤드리스 비교 기준)
    headless.py                   헤드리스 Firefox A~I 100검사(표준 라이브러리만)
    record-original-panels.py     원본 페이지 오라클 2회 기록(치환 목록 포함)
    compare-panels.py             Rust 기대값 vs 원본 오라클 허용오차 0 대조
    verdict-cases.json            verdict 문구표 입력(생성물, 원본 2회 기록 입력)
    stage3-fixtures.json         3단계 고정 합성 서버 응답(수작성 입력)
    expected-stage3.json         3단계 기대 표시값(생성물)
    record-original-stage3.cjs   3단계 원본 모듈 오라클(2회 실행)
    record-original-help.py      도움말 DOM 오라클(페이지 2회 로드)
    compare-stage3.py            3단계 기대값 vs 원본 모듈 오라클(허용오차 0)
    expected-stage4.json         4단계 관심목록 저장 형식·연구 불가 문구 기대값(생성물)
    record-original-stage4.py    4단계 원본 오라클(페이지 2회: localStorage·연구 문구)
    compare-stage4.py            4단계 기대값 vs 원본 오라클(허용오차 0)
    original-panels.json          원본 페이지 기록(생성물, gitignore)
    verify.sh                     전체 검증 순서
    headless-report.json          마지막 결과(생성물, gitignore)
  src/
    lib.rs                        모듈·계약 상수
    fmt.rs                        원본 같은 이름의 표시 조합(fmtP·fmtT·fmtEv·opWord·resultWord·cardOne·toFixed·fmtClock)
    panels.rs                     고정 자료·슬롯·카드 표시 모델(검증된 crate 호출)
    stage2.rs                     지표·매물대·저점 구조 패널 표시 모델
    stage3.rs                     패턴·구조 근거·모니터 표시 + 오버레이 입력
    help_text.rs                  원본 도움말·용어 문구(추출 생성)
    api.rs                        5단계 API 모드 판정·오류 봉투·프레임 선택
    ─ 6단계 검증
    verification/e2e-shared.py    실제 shared 서버(seed 복사본)+헤드리스 E2E
    verification/verify-ui-assets.py  기본·비교 내장 자산의 바이트 대조
    ─ 7단계
    sector.rs                     섹터 v2 목록·개요·노드 표시 계약 이식
    verification/record-original-sector.py  원본 섹터 표시 계약 2회 기록
    verification/compare-sector.py          7단계 기대값 vs 원본 0 비교
    ─ 8a
    screener_model.rs             스크리너 판정 모델 이식(표시 판정 전용)
    verification/record-original-screener-model.cjs  원본 모델 Node 2회 기록
    verification/compare-screener-model.py          8a 기대값 vs 원본 0 비교
    ─ 8b
    screener_panel.rs             스크리너 패널 행·헤더·상태 표시 이식
    verification/screener-panel-fixtures.json  8b 고정 frames/대상/필터
    verification/record-original-screener-panel.py  원본 패널 DOM 4상태 2회 기록
    verification/compare-screener-panel.py          8b 기대값 vs 원본 0 비교
    watchlist.rs                  관심목록 상태·localStorage 저장 계약 이식
    realtime.rs                   실시간 수신·15초 신선도·EventSource 표시
    verdict.rs                    verdict.js 라벨 매핑 이식 + 오라클 입력
    app.rs                        wasm 진입점·DOM·이벤트·차트 연결
  web/
    index.html                    손으로 쓴 껍데기 + 생성 글루 초기 호출 한 줄
    css/                          원본 CSS 복사(수정 금지) + ui-shell.css(새로 만든 최소 CSS)
    pkg/                          build-wasm.sh 산출물(생성물, gitignore)
  tests/native.rs                 네이티브 시험 8개
```

CSS: `results/dashboard/chart-first.html`의 `<style>` 블록과 `stable-layout.css`·
`live-glass.css`·`screener.css`를 **그대로 복사**했다(수정 없음, 출처 sha는
[VERIFICATION.md](VERIFICATION.md)). 캔버스·탭·새 슬롯의 최소 배치는 새로 만든
`web/css/ui-shell.css`에만 있다.

## 4. 고정 자료

- 원본(공개 내장): `results/dashboard/data.js`의 `exp008`(14종목). 파일 sha256은
  `9be2d2944b64dccb7a4670ded207576b8d7bdcc7dfd95645a05d61395be4e48a`.
- 종목 두 개(005930.KS 삼성전자, AAPL 애플) × 주기 두 개(D, W) × 마지막 160봉.
  프레임은 `produce` 출력(candles·state·lines·marks)에 고정 시각 메타
  (`source=data.js`, `fetchedAt=2026-09-05T09:30:00+09:00`, `marketSession=closed`,
  `lastConfirmedTime`, `confirmed=true`)를 붙인 것이다.
- `fetch`·서버·공급처 호출은 없다. 자료는 wasm에 `include_str!`로 들어간다.
- 각 종목 일봉에는 네이티브 `chart-low-entry`의 `lowEntry` 출력
  (`request`·`panel`·`describe`)이 함께 들어간다(2.4절).
- 재생성: `./build-wasm.sh --check-fixture`(재생성 후 바이트 비교) 또는
  `./build-wasm.sh --regen-fixture`. 기본 실행은 고정 자료가 없을 때만 만든다.
  `data.js` 경로는 `CHART_UI_DATA_JS`로 바꿀 수 있다(기본 상대 경로만 사용).

## 5. 빌드

```bash
cd rust/ui
./build-wasm.sh              # wasm + 글루 생성
./build-wasm.sh --check-repro # Rust 재컴파일 + 글루 재생성 해시 비교
./build-wasm.sh --check-fixture # data.js → 고정 자료·기대 패널 바이트 재현 확인
```

- `cargo build --release --locked --target wasm32-unknown-unknown --features wasm`
- `wasm-bindgen 0.2.130 --target web --out-name ui --no-typescript`
- 산출물: `web/pkg/{ui.js, ui_bg.wasm, build-info.json}`.
  `build-info.json`에 fixture·기대 패널·페이지·wasm·글루 sha256을 기록한다.
- `wasm` 기능이 `chart-renderer/wasm`을 켠다. 네이티브 시험은 기본 기능(wasm 없음)으로
  컴파일되므로 DOM·web-sys를 쓰지 않는다.

## 6. 실행

```bash
cd rust/ui
python3 -m http.server 0 --bind 127.0.0.1 --directory web
# 출력된 포트의 /index.html
```

- 같은 출처·정적 파일만 쓴다. **8734/8735 포트는 쓰지 않는다.**
- `file://…/rust/ui/web/index.html` 직접 열기도 이 환경의 Firefox 161에서 동작했다
  (검증 H). 브라우저·정책에 따라 다를 수 있으며, 이 단계는 `fetch`를 쓰지 않는다.

## 7. 검증

```bash
cd rust/ui
./verification/verify.sh
```

1. `cargo test --locked` — 네이티브 시험 **31개**(단위 17 + 통합 14).
2. `./build-wasm.sh --check-fixture` — 공개 내장 자료에서 고정 자료·기대 패널·판단
   케이스 재생성 바이트 비교.
3. `./build-wasm.sh --check-repro` — wasm·글루 해시 재현.
4. `python3 verification/headless.py` — 헤드리스 Firefox A~J **131/131**.
5. `python3 verification/record-original-panels.py` + `compare-panels.py` — 원본 페이지
   재로드 2회 바이트 동일 + Rust 기대값 허용오차 0 대조 **170검사**.
6. `node verification/record-original-stage3.cjs` + `record-original-help.py` +
   `compare-stage3.py` — 3단계 원본 모듈·도움말 오라클 2회 실행 + 대조 **22검사**.
7. 해시·검증 요약 출력.

수치·해시·미검증 범위는 [VERIFICATION.md](VERIFICATION.md)에 있다.

## 8. 원본과 다른 점(정직한 차이)

- `#chart`는 lightweight-charts div가 아니라 **캔버스**다. 원본과 픽셀 동일을
  주장하지 않는다. 캔들 개수·위치·색·결정성으로만 검증한다.
- 패널 탭(`#panelTabs`)을 새로 두었다. 원본은 `details` 접기 구조뿐이었는데,
  계획(UI-PLAN)의 "패널 탭" 요구를 위해 탭 버튼이 `details` 그룹을 열고 닫는다.
- 4시간·월봉은 "자료 없음", 주봉 진입·관찰은 "미이식"으로 표시한다. 원본 문구와
  다른 부분이며, 다른 주기 판정으로 채우지 않는다.
- `verdictLabel`은 이제 원본 `verdict.js` 매핑 문구(관망·홀드·매수·매도·판단 보류)를
  쓴다. 원본 `verdict-panel.js`의 통합 해석(시장 VIX·저점 교차)은 연결하지 않았다.
- 표시 숫자는 `intl_number`(원본 `toLocaleString` 대조) 기반이다. `fmtT`의
  숫자(유닉스 초) 시각 표기는 옮기지 않았고, 고정 자료는 문자열 날짜만 쓴다.
- 진입 조건 상세 표(`entryCompare`)·다중 전략 선택·`maxAtr` 선택·관심 목록 저장·
  도움말 전체 문구는 이 단계에 없다.
- `indicatorChart`는 원본 lightweight-charts 차트가 아니라 Rust 캔버스 미니 차트다.
  같은 검증 시계열을 그리며, 픽셀 동일은 주장하지 않는다.
- 지표 `none`(숨김) 상태의 내부 수치 텍스트는 원본처럼 이전 값을 남기지 않고 비운다.
  표시되지 않는 값이므로 오라클 비교에서도 숨김 여부·도움말만 비교한다.
- 저점 구조 패널은 원본에서 전략군이 `low`일 때만 보이는 패널이지만, 이 화면은
  검증된 출력을 보여 주기 위해 전략군 고정(legacy)에서도 항상 표시한다(문구에
  "저점 매수 선택 시 차트에 표시"가 포함된다).
- 3단계 패턴·구조·모니터는 **고정 합성 응답**만 표시한다. 화면에 "실제 서버 연결은
  통합 단계"를 적고, 실제 `/api/*` 호출은 하지 않는다. 섹터 v2 원본 DOM 오라클은
  미이식/미검증이고, hatch는 렌더러 스키마로 적용됐다(픽셀 동일 아님).
- 4단계 관심목록 행의 **조회·판단 상태**는 서버 연결이 없어 표시하지 않는다. 실시간은
  실제 토스·EventSource 서버가 없으면 "미연결"만 표시하며, 모의 SSE 서버로만 검증했다.
  섹터 v2·스크리너·연구 연결 화면은 미이식(다음 단계)이다.
- 5단계(축소)에서도 **차트만 서버 데이터**다. 진입·종합판단은 서버 응답이 있을 때 최소
  필드만 매핑하고, 판단 근거·지표·매물대·저점 구조·패턴·모니터·관심목록 상태의 완전
  매핑은 미이식이다.
- 6단계 E2E는 **고정 시계+seed 복사본**의 합성 AEHR 일봉만 검증한다. 실제 장중 시세·
  실시간 체결·대량·성능은 미검증이다. 연구 화면 연결 표시는 미이식이며, 14종목
  내장 자료는 8c에서 D/W 160봉으로 이식했다. 접근성 전체는 여전히 미검증이다.
- E2E 빌드를 위해 `rust/Cargo.lock`에 기존 `chart-structure-evidence` 항목이 생성됐다
  (cargo가 lock만 갱신, 소스 수정 없음).
