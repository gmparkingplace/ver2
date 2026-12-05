# chart-renderer — 브라우저 차트 렌더러 (Rust → WebAssembly)

차트 보조기의 화면 가운데 **차트 렌더러**를 Rust로 옮긴 독립 crate다. 좌표·눈금·캔들·
거래량·마커·강조를 DOM 없이 순수 Rust로 계산하고, 같은 계산 결과(장면)를
WebAssembly에서 캔버스 2D로 그린다. 지표·판단 계산은 하지 않는다. 이미 검증된
`chart-entry-core::produce` / `chart-observation` 출력 JSON을 입력으로 받는다.

- 루트 `rust/Cargo.toml` 워크스페이스와 분리된 **독립 `[workspace]`** 이며
  `crate-type = ["cdylib", "rlib"]`이다.
- 이 디렉터리 밖은 수정하지 않는다. `chart-view`(마커 배치)와
  `chart-entry-core`(데모·내장 프레임 생성)는 **경로 의존으로 재사용**만 한다.

## 1. 로딩 모드 (문서화된 계약)

| 페이지 주소/방식 | 동작 |
|---|---|
| `http(s)://…/index.html?server=http://127.0.0.1:PORT&code=종목` | Rust 서버의 `GET /api/screener/frames?codes=종목` 응답에서 `rows[0].frame`을 꺼내 렌더러 입력으로 쓴다. 서버 주소는 **질의 또는 호스트가 설정한 `window.__chartServer` 전역으로만** 받고 하드코딩·자동 탐색하지 않는다. |
| `http(s)://…/index.html?demo=1` | 페이지에 포함된 고정 데모 프레임(`#chart-frame`)을 쓴다. 서버 없음의 자동 폴백이 아니라 **명시적 선택**이다. |
| `http(s)://…/index.html` (그 밖) | **"서버 없음"** 을 캔버스에 명시하고 데모로 대체하지 않는다. |
| `file:///…/web/offline.html?code=종목` | 서버 없이 단일 파일에 포함된 **공개 내장 14종목** 자료로 상호작용한다. 질의 `code`가 없으면 첫 종목. |
| `file:///…/web/index.html` | 내장 자료가 없는 페이지이므로 `offline.html`을 쓰라는 안내를 표시한다. |

`render(canvas_id, frame_json, view_json)` 생성 글루 export는 정적 JSON 입력 경로로
그대로 남아 있다. 서버·내장 로딩은 그 위에 얹은 추가 경로다.

### 실제 Rust 서버 응답

- 실행: `chart-assistant serve --saved-db <절대경로 DB> --port 0`
- 응답: `/api/screener/frames?codes=SATL` → `{"rows":[{"symbol","status","frame":{…}}],"checkedAt"}`
  - `frame`은 `chart-entry-core::produce` 계약(캔들·state·lines·marks·source·tf)이다.
- 검증에서 **실제 Rust 서버를 띄워 응답 바이트를 기록**하고, 같은 출처 정적 서버가
  그 바이트를 그대로 돌려줄 때 렌더러가 fetch·파싱·그리기 하는지 확인한다.
- **CORS 제약(측정)**: Rust 서버는 `Access-Control-Allow-Origin`을 보내지 않는다.
  그래서 렌더러 페이지와 서버가 **다른 출처**이면 브라우저 fetch가 거부된다. 이때
  렌더러는 데모로 대체하지 않고 "서버 응답 실패"를 표시한다(헤드리스 시나리오 D).
  같은 출처에서 정적 파일과 API를 함께 내보내는 구성(원본 Python 서버가 그랬고
  Rust 앱 서버가 지향하는 구성)에서는 동작한다. 서버 헤더 변경은 이 crate 범위 밖이다.

## 2. 화면 요소

- 캔들 몸통·꼬리(상승 빨강 `#ff777f`, 하락 파랑 `#75aaff`), sma20/sma60 선.
- **거래량 막대**: 하단 별도 pane. 원본 `chart-theme.js`의 반투명 색을 배경 위에
  합성한 고정 색(`#964d55`/`#4a699c`)으로 그려 픽셀 단언이 결정적이다.
- **선택 봉 강조선**: `#f1b65d` 세로 1px 선. 기본 선택은 최신 봉.
- **잠정 표시**: `frame.confirmed === false`이면 좌상단 "잠정" 배지 + 마커 문구
  접두 `잠정 `.
- **휩소 색 규칙**: 원본 `renderMarkers`의 19봉 규칙(같은 전략 표식이 현재 봉의
  19봉 전부터 4개 이상이면 `#f1b65d`)을 옮겼다. 텍스트 폭이 아니라 표식 시각의
  봉 인덱스로 센다.
- **y축 가격 라벨·x축 시간 라벨**: 1·2·5 배수 가격 눈금, 겹침 회피 시간 라벨.
- **호버 가격·시각**: 크로스헤어 세로/가로 점선, y축 가격 라벨, x축 시간 라벨,
  상단 오른쪽 읽기 상자(`시각 … · 가격 …`).

### 오버레이 스키마 (`frame.overlays`, 3단계)

`render(canvas_id, frame_json, view_json)`의 `frame_json.overlays` 배열로 임의 도형을
받는다. 좌표는 **봉 인덱스·가격**이며 픽셀 변환은 렌더러가 한다. 기존 `lines`/`marks`
입력은 그대로 동작한다(overlays 없음/null/빈 배열도 동일).

점 좌표(도형 종류별 `points` 또는 `x1/y1/x2/y2`):

| 표기 | 의미 |
|---|---|
| `{"index": 12.5, "price": 101.2}` | 봉 인덱스(정수·소수). 소수는 인접 봉 사이 선형 투영 |
| `{"time": "2024-01-02", "price": 101.2}` | 프레임 `candles[].time`과 일치하는 봉(첫 인덱스) |
| `{"anchorTime": "2024-01-02", "logicalOffset": 20, "price": 101.2}` | 기준 봉 + 봉 오프셋(원본 `pattern-overlay.js`의 `anchorTime`+`logicalOffset`) |

도형 4종:

| type | 필드 | 좌표 | 규칙 |
|---|---|---|---|
| `polyline` | `points`(2+), `color`, `width`, `dash` | points | 색 필수. 점 2개 미만/모든 점 동일 → skip |
| `polygon` | `points`(3+), `fill`, `opacity`, `border`, `width`, `dash`, `hatch` | points | fill 또는 border 필수. 점 3개 미만/면적 0 → skip. `opacity`(0..1, 기본 1)는 **채우기에만** 적용. `hatch`가 있으면 fill 위에 대각선 |
| `box` | `x1,y1,x2,y2`(x=인덱스, y=가격), `fill`, `opacity`, `border`, `width` | 직접 | fill 또는 border 필수. x1==x2 또는 y1==y2 → skip |
| `segment` | `x1,y1,x2,y2`, `color`, `width`, `dash` | 직접 | 색 필수. 두 끝점 동일 → skip |

- `hatch`(polygon 전용, 선택): `{"color":"#65404a","spacing":20,"angle":45,"width":1,"opacity":1}`.
  - 기본값: `spacing=20px`, `angle=45도`, `width=1px`, `opacity=1`, 색 필수.
  - 폴리곤 내부로 clip해 fill 위에 대각선을 그린다. `hatch.color`가 없거나 형식이
    틀리면 hatch만 무시하고 폴리곤은 그대로 그린다(도형 skip 아님).
  - 위상은 캔버스 원점 기준으로 고정(결정적). 원본 SVG hatch와 위상·AA는 다를 수
    있어 픽셀 동일을 주장하지 않는다.
- 색: CSS 색 문자열(`#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `hsl()`, `hsla()`).
- `width`: px(>0, 기본 1, 최대 8). `dash`: px 배열(예 `[6,4]`, 최대 8개, 양수; 없으면 실선).
- `time`/`anchorTime`이 프레임에 없으면 **그 도형만 skip**(조용한 0점 대체 없음).
- 잘못된 타입·필드·퇴화 도형은 frame 오류가 아니라 그 도형만 skip하며
  `frame.overlaysSkipped`/장면 `overlaysSkipped`로 센다. `overlays`가 배열이 아니면
  frame 오류다.
- 상한: 도형 128개, 도형당 점 512개(초과분 skip). 모든 도형은 가격 플롯에 clip되고
  캔들 뒤에 그린다.
- 오버레이 hatch는 구현했지만 원본 SVG hatch(20px, x=-h 위상)와 위상·AA가 달라
  픽셀 동일을 주장하지 않는다.
  lightweight-charts/SVG 원본과 픽셀 동일은 주장하지 않는다.

## 3. 접근성·키보드 (최소선)

- 캔버스: `role="img"`, `tabindex="0"`, Rust가 갱신하는 `aria-label`(종목·보이는
  구간·선택 봉·가격 범위·status), `aria-busy`.
- 키보드: ←/→ 선택 봉 이동, `+`/`=` 확대, `-`/`_` 축소, Esc 확대·이동·크로스헤어
  초기화(선택 봉은 유지).
- 스크린리더 완전 지원은 주장하지 않는다(미검증).

## 4. `file://` 오프라인

`web/offline.html`은 서버·CDN 없이 열리는 **단일 파일**이다.

- 포함: 생성 글루(`wasm-bindgen --target no-modules`), wasm 바이트(base64),
  공개 내장 자료(아래), 로더.
- **환경별 제약(측정·보고)**:
  - 이 저장소 Firefox 161 헤드리스에서는 `file://` 같은 디렉터리
    `pkg/renderer_bg.wasm` fetch가 성공했고, 부모 디렉터리 상대
    `../../results/dashboard/data.js` fetch는 `NetworkError`로 막혔다.
  - 데스크톱(웹뷰) 검증에서는 `file://`의 wasm-bindgen 글루 기본
    `fetch('renderer_bg.wasm')`이 CORS로 실패했다(리드 보고).
  - 따라서 **fetch에 의존하지 않는다.** wasm을 base64로 파일에 넣고, 빌드가 생성한
    로더가 그 바이트를 생성 글루의 문서화된 초기화 함수 `wasm_bindgen(bytes)`에
    넘긴다. 생성 글루는 네트워크 없이 `WebAssembly.instantiate`로 컴파일한다.
- **로더는 손으로 페이지에 쓰지 않는다.** `verification/build-offline.py`가
  로더 코드를 생성해 템플릿의 `__LOADER_JS__` 자리에 주입하고, 산출물 맨 앞에
  "빌드 생성 파일" 배너를 붙인다. 생성 글루는 수정하지 않는다. 업무 로직은
  Rust/WASM 안에만 있다.
- 내장 자료: `results/dashboard/data.js`의 공개 내장 실험(lab008, 14종목)에서
  **마지막 160봉만** 잘라 `chart-entry-core::produce`에 넣은 출력(캔들·sma20/sma60·
  A/B/C/F 표식)이다. 전체 36MB를 복사하지 않고, 개인·동결 자료를 쓰지 않는다.
  원본 `data.js` sha256은 `9be2d2944b64dccb7a4670ded207576b8d7bdcc7dfd95645a05d61395be4e48a`.

## 5. 파일 구성

```
rust/renderer/
  Cargo.toml / Cargo.lock   독립 워크스페이스, 고정 의존성
  build-wasm.sh             cargo build + wasm-bindgen --target web (버전·인자 고정)
  src/
    frame.rs                produce 출력 JSON 파서(캔들·선·marks·confirmed)
    geom.rs                 봉↔x, 가격↔y, 보이는 범위, 캔들 픽셀 사각형
    ticks.rs                y축 1·2·5 눈금, x축 시간 라벨
    view.rs                 확대·이동·크로스헤어·선택 상태
    markers.rs              frame.marks→마커, 휩소 색, chart-view::arrange 재사용
    scene.rs                캔들·거래량 pane·선택선·잠정·선·마커·축·호버 장면
    web.rs                  wasm 시작·모드 로딩·fetch·이벤트·키보드·캔버스 2D
  web/
    index.html              서버/데모 페이지(제품 JS는 생성 글루 init 한 줄)
    offline.template.html   오프라인 단일 파일 템플릿(손으로 작성)
    pkg/                    build-wasm.sh 산출물(생성물, gitignore)
    offline.html            build-offline.py가 생성(글루·wasm·자료·로더 주입, gitignore)
  oracle/                   원본 JS 두 실행 오라클(143사례)
  verification/
    record-layout.cjs, run-layout-oracle.sh   마커 배치 오라클
    build-offline.py        단일 파일 오프라인 빌드(빌드 생성 로더 포함)
    headless.py             6 시나리오 42검사, 표준 라이브러리만
    verify.sh               전체 순서
    demo-frame.json         고정 데모 프레임(합성)
    builtin-data.json       내장 자료(생성물, gitignore)
    headless-report.json    마지막 결과(생성물, gitignore)
  examples/
    gen_demo_frame.rs       고정 데모 프레임 생성(produce)
    gen_builtin_data.rs     내장 자료 생성(data.js→produce)
  tests/                    x86 통합 시험 81개
```

## 6. 빌드

```bash
cd rust/renderer
CARGO_TARGET_DIR=/tmp/chart-wasm-target ./build-wasm.sh --check-repro
CARGO_TARGET_DIR=/tmp/chart-wasm-target ./build-wasm.sh --single-file
cargo run --example gen_demo_frame -- 120 > verification/demo-frame.json
cargo run --example gen_builtin_data -- ../../results/dashboard/data.js verification/builtin-data.json 160
python3 verification/build-offline.py
```

- `build-wasm.sh`: `--release --locked --target wasm32-unknown-unknown --features wasm`,
  wasm-bindgen CLI 0.2.130, `--target web`, `--no-typescript`. `--check-repro`로
  Rust 재컴파일+wasm-bindgen 재생성 해시 동일을 확인한다.
- `build-wasm.sh --single-file`: wasm 빌드 뒤 `build-offline.py`를 호출해
  `web/offline.html`을 **생성**한다(내장 자료가 없으면 data.js에서 만든다).
- `build-offline.py`: 원시 Rust wasm에 wasm-bindgen `--target no-modules`를 실행하고,
  글루·wasm base64·내장 자료·**빌드 생성 로더**를 템플릿에 넣어
  `web/offline.html`을 만든다. 산출물 첫 줄에 "빌드 생성 파일" 배너를 붙인다.
- 산출물: `web/pkg/{renderer.js,renderer_bg.wasm,build-info.json}`, `web/offline.html`.
- 같은 소스 바이트는 같은 해시를 낸다(소스 줄바꿈 변경 시 패닉 위치 문자열 때문에
  wasm 해시가 달라질 수 있음).

## 7. 실행

```bash
cd rust/renderer
python3 -m http.server 0 --bind 127.0.0.1 --directory web
# 브라우저에서 ?server=…&code=… 또는 ?demo=1
```

오프라인은 `web/offline.html`을 브라우저로 직접 연다.

## 8. 검증

```bash
cd rust/renderer
./verification/verify.sh
```

1. 내장 자료 재생성(`gen_builtin_data`) — `verification/builtin-data.json`
2. 원본 `chart-layout.js` 오라클 두 프로세스 재기록·비교(143사례)
3. `cargo test --locked` — x86 시험 81개
4. `build-wasm.sh --check-repro`
5. `build-offline.py`
6. `verification/headless.py` — 6 시나리오 42검사

수치·해시·미검증 범위는 [VERIFICATION.md](VERIFICATION.md)에 있다.

## 9. 원본 대조 범위 (중요)

| 대상 | 검증 방식 |
|---|---|
| `chart-layout.js::arrange` | 원본 JS를 두 번 실행한 오라클과 **허용오차 0**. 143사례 전부 일치(`chart-view` 구현 재사용 + 이 crate 재대조). |
| lightweight-charts 내부 좌표·축·픽셀 | **원본 대조 불가**(공개 API 기록 없음). 자체 결정성·기하 관계로만 검증. 원본 픽셀 동일을 주장하지 않는다. |
| 휩소 색 규칙 | 원본 `renderMarkers`의 19봉 규칙을 옮겼고 단위·헤드리스 픽셀로 확인. 원본 브라우저 픽셀과 동일 비교는 아니다. |
| 잠정/확정 표시·거래량 pane·선택선·호버 읽기 | 원본과 동일 그림이 아니라 렌더러 자체 구현. |
| 서버·`file://` 로딩 | 실제 실행으로만 확인(아래 미검증 참고). |

## 10. 미구현·미검증 (통과로 세지 않음)

- lightweight-charts와 픽셀·동작 동일성: 대조 불가, 주장하지 않는다.
- **교차 출처 서버 fetch**: 현재 Rust 서버가 CORS 헤더를 보내지 않아 같은 출처
  구성에서만 동작한다. 서버 변경은 이 crate 범위 밖(측정·오류 표시만 검증).
- `window.__chartServer` 전역 설정 경로: 코드에 있으나 자동 검증하지 않았다.
- `file://` 로딩은 환경별 브라우저 정책에 따라 다르다(이 저장소 Firefox 161
  헤드리스에서는 같은 디렉터리 wasm fetch가 성공, 데스크톱 웹뷰에서는 CORS 실패
  보고). 이 단일 파일은 fetch를 쓰지 않지만, Firefox 외 브라우저에서의 동작은
  검증하지 않았다.
- Firefox 이외 브라우저의 `file://`·fetch 정책, 실제 앱 화면(chart-first.html) 교체,
  패널·관심종목·스크리너·연구 화면, 모바일, 성능 회귀.
- 스크린리더 완전 지원(최소 role/aria/키보드만), 선택 봉 이동의 음성 안내.
- `rust-anything gate`는 메타파일이 없어 종료 2이며 통과로 주장하지 않는다.
