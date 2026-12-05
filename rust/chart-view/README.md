# chart-view

`chart-view`는 차트 보조기의 화면 단위 순수 로직을 Rust로 옮긴 독립 라이브러리다. DOM, 캔버스, 차트 라이브러리, 네트워크, 시계, 난수에 의존하지 않는다. 좌표·텍스트 폭·현재 시각·논리 범위는 호출자가 넣고, 이 크레이트는 상태 전이와 계산 결과만 돌려준다. 같은 코드가 네이티브 시험과 훗날 WebAssembly 빌드에 함께 쓰이는 것을 목표로 한다.

> 이 크레이트는 **화면 자체를 구현하지 않는다.** `chart-first.html`의 차트 렌더러, OHLC 문구, 관찰 모델 판정, 테마, `LightweightCharts`, `ResizeObserver`, `requestAnimationFrame` 연결은 포함하지 않는다. 아래 "범위 밖"을 먼저 확인한다.

## 1. 이식 범위

원본과 대응:

| 원본 | 이 크레이트 |
|---|---|
| `results/dashboard/chart-util.js` 전체 | `metaKey`, `validFrame`, `selectFrame`, `barDateVal`, `latestTime`, `rangeStartIdx`, `obsTransitions`, `pickObsLabels`, `bidxOf` |
| `results/dashboard/chart-layout.js` 전체 | `arrange` — 후보 필터, 우선순위, 아이콘 18px 충돌, 텍스트 상자 8px 여백, 경계, 최종 순서 |
| `chart-first.html` `initChart()`의 상호작용 | 클릭 선택, 호버 미리보기, 5px 드래그, ArrowLeft/Right, Enter, 논리 범위 줌, resize, 보이는 시간 범위/논리 범위/크기 콜백 |
| `chart-first.html` `applyPresetRange` | 시간 프리셋 버튼의 `rangeStartIdx` 기반 범위 이동 (`fitContent`/`setVisibleRange`) |
| `chart-first.html` `zoom` | 중심·반폭 배율 |
| `chart-first.html` `asOfIdx` | 선택 봉 인덱스, falsy 선택은 최신 봉 |

다음은 **범위 밖**이다.

- `renderMarkers`의 마커 색(휩소), 잠정 표시, `ChartLegend` 색, `LowStructurePanel` 마커 합성
- `buildObservationSeries`, `ObsModel.judgeObs`, OHLC/가격/거래량 문자열 포맷
- `paintSelLine`/`paintCandleReadout`/`paintPreset`의 실제 DOM 그리기
- 차트 라이브러리, `ChartTheme`, `ResizeObserver`, `requestAnimationFrame`, `canvas.measureText`
- 시세 공급처, 서버, 파일, 개인 데이터, 기존 앱 수정

이 크레이트는 렌더러가 호출할 **타입 API**와, 앱/WebAssembly 로더가 호출할 **JSON 디스패치**를 함께 공개한다.

## 2. 이름과 공개 API

- 패키지: `chart-view`
- 라이브러리: `chart_view`
- JSON 프로토콜: `chart-view/1`
- Rust edition: 2021, `#![forbid(unsafe_code)]`

```rust
use chart_view::{
    dispatch_json, dispatch_value, capabilities_json,
    Frame, Candle, BarTime, TimeZone,
    select_frame, valid_frame, latest_time, range_start_idx,
    obs_transitions, pick_obs_labels, bidx_of,
    Marker, arrange,
    ChartInteraction, Effect, LogicalRange, ChartOptions,
};
```

### 시간·달력

```rust
pub enum TimeZone { Utc, AsiaSeoul, AmericaNewYork }
pub enum BarTime { Missing, Null, Bool(bool), Number(f64), Text(String), Other }

pub fn bar_date_val(zone: TimeZone, time: &BarTime)
    -> Result<Option<i64>, TimeError>;
pub fn set_month_local(zone: TimeZone, epoch_ms: i64, delta_months: i32)
    -> Result<i64, TimeError>;
pub fn local_datetime(zone: TimeZone, epoch_ms: i64)
    -> Result<CivilDateTime, TimeError>;
```

`bar_date_val`은 `new Date(t*1000)`(숫자)과 `new Date(t + "T00:00:00")`(문자열)의 결과를 epoch 밀리초로 돌려준다. `set_month_local`은 JavaScript `Date#setMonth`와 같은 로컬 달력 연산이다.

### 프레임과 관찰

```rust
pub struct Frame {
    pub symbol: Option<String>,
    pub candles: Vec<Candle>,
    pub tf: Option<String>,
    pub weekly: Option<Box<Frame>>,
    pub monthly: Option<Box<Frame>>,
    pub h4: Option<Box<Frame>>,
}

pub fn select_frame<'a>(
    payload: Option<&'a Frame>, tf: &str, intraday: Option<&'a Frame>,
) -> Option<(&'a Frame, FrameSource)>;

pub fn range_start_idx(zone: TimeZone, frame: &Frame, preset: Option<&str>)
    -> Result<RangeStart, TimeError>;
```

`selectFrame`은 주기 자료가 없을 때 다른 주기로 대체하지 않는다. `RangeStart`에는 `index`와 함께 `invalid_latest`, `invalid_candle_times`가 들어 있어 날짜로 해석할 수 없는 값이 0으로 조용히 바뀌지 않았음을 드러낸다.

### 레이아웃

```rust
pub struct Marker {
    pub time: BarTime,
    pub position: BarTime,
    pub shape: Option<serde_json::Value>,
    pub text: Option<String>,
    pub extra: BTreeMap<String, serde_json::Value>,
}

pub fn arrange<M>(
    markers: &[Marker],
    width: f64,
    selected_time: Option<&BarTime>,
    coordinates: &[Option<f64>], // markers와 같은 길이, None = 비유한 좌표
    measure: M,                  // 텍스트 폭, 호출자 주입
) -> Result<LayoutResult, LayoutError>
where M: Fn(&str) -> f64;
```

`coordinates[i]`와 `measure`는 원본의 `coordinate(marker.time)`과 `measure(original.text)`에 대응한다. `measure`가 비유한 값을 돌려주면 조용한 대체 없이 `LayoutError::NonFiniteMeasurement`가 된다.

### 상호작용

```rust
pub struct ChartInteraction { /* selectedAsOf, preset, progUntil, ... */ }

impl ChartInteraction {
    pub fn pointer_down(&mut self, x: f64, y: f64);
    pub fn pointer_move(&mut self, x: f64, y: f64) -> bool; // 5px 초과 여부
    pub fn pointer_up(&mut self);
    pub fn pointer_cancel(&mut self);
    pub fn click(&mut self, times: Option<&[BarTime]>, time: Option<&BarTime>) -> Vec<Effect>;
    pub fn crosshair(&mut self, times: Option<&[BarTime]>, time: Option<&BarTime>) -> Vec<Effect>;
    pub fn key(&mut self, times: Option<&[BarTime]>, key: &str) -> Vec<Effect>;
    pub fn zoom(factor: f64, range: Option<LogicalRange>) -> Option<LogicalRange>;
    pub fn resize(&mut self, now_ms: f64, width: f64, height: f64,
                  range: Option<LogicalRange>) -> Vec<Effect>;
    pub fn visible_time_range_changed(&mut self, now_ms: f64, has_candles: bool)
        -> Vec<Effect>;
    pub fn visible_logical_range_changed(&mut self) -> Vec<Effect>;
    pub fn size_changed(&mut self) -> Vec<Effect>;
    pub fn flush_markers(&mut self) -> Vec<Effect>;
    pub fn apply_preset_range(&mut self, zone: TimeZone,
        times: Option<&[BarTime]>, now_ms: f64) -> Result<Vec<Effect>, TimeError>;
}
```

`Effect`는 렌더러가 수행할 일을 나타낸다: `PaintCandleReadout`, `PaintSelLine`, `RestoreObsPreview`, `RenderAll`, `RenderMarkers`, `ScheduleMarkers`, `PaintPreset`, `ClickGrounds`, `PreventDefault`, `ApplyOptions`, `SetLogicalRange`, `SetVisibleTimeRange`, `FitContent`.

## 3. JSON 디스패치

WebAssembly 로더/앱은 문자열 하나로 호출하고, 항상 같은 봉투를 받는다.

```json
{"ok":true,"result":...}
{"ok":false,"error":{"code":"unsupported_time_zone","message":"..."}}
```

```rust
pub fn dispatch_json(input: &str) -> String;   // 파싱 실패도 error 봉투
pub fn dispatch_value(input: &serde_json::Value) -> serde_json::Value;
pub fn capabilities_json() -> String;
```

### 연산

| `op` | 입력 | 결과 |
|---|---|---|
| `capabilities` | — | 프로토콜, 크레이트, 버전, 지원 시간대·연도, 범위 밖 목록 |
| `metaKey` | `symbol`, `tf` | `"symbol#tf"` |
| `validFrame` | `frame` | `false`/`true`, 또는 falsy 입력 그대로(`null` 포함) |
| `selectFrame` | `payload`, `tf`, 선택 `intraday` | `{"source":"root"\|"weekly"\|"monthly"\|"h4"\|"intraday"}` 또는 `{"source":null}` |
| `barDateVal` | `time`(생략 가능), `timeZone` | `{"valid":true,"epochMs":...}` 또는 `{"valid":false}` |
| `latestTime` | `frame` | 마지막 봉의 `time` 또는 `null` |
| `rangeStartIdx` | `frame`, 선택 `preset`, `timeZone` | `{"index":...,"invalidLatest":...,"invalidCandleTimes":...}` |
| `obsTransitions` | `markers` 배열 | `[{"i":...,"m":...}]` |
| `pickObsLabels` | `markers`, 선택 `selectedIndex` | `[{"i":...,"m":...,"showText":...}]` |
| `bidxOf` | `frame`, 선택 `time` | `{"index":...}` |
| `arrange` | `markers`, `width`, 선택 `selectedTime`, `coordinates`, `textWidths` | `{"markers":[],"boxes":[],"icons":[]}` |
| `interaction` | `frame`, 선택 `initial`, `events` | `{"transitions":[...],"finalState":...}` |

`arrange`의 `coordinates`는 마커와 같은 길이의 배열이고 `null`은 비유한 좌표다. `textWidths`는 `{"텍스트": 폭}` 지도다. 측정값이 없으면 `missing_measurement` 오류다.

`interaction`의 이벤트:

```json
{"type":"pointerDown","x":100,"y":100}
{"type":"pointerMove","x":103,"y":104}
{"type":"pointerUp"}
{"type":"pointerCancel"}
{"type":"click","time":1001}
{"type":"crosshair","time":1002}
{"type":"key","key":"ArrowLeft"}
{"type":"zoom","factor":0.7,"range":{"from":10,"to":20}}
{"type":"resize","now":5000,"width":640,"height":480,"range":{"from":3,"to":9}}
{"type":"visibleTimeRangeChange","now":5000,"hasCandles":true}
{"type":"visibleLogicalRangeChange"}
{"type":"sizeChange"}
{"type":"flushMarkers"}
{"type":"applyPresetRange","now":5000,"timeZone":"Asia/Seoul"}
```

`now`는 `Date.now()` 주입값이다. `interaction`은 이벤트마다 `event`, `effects`, `state`를 돌려주며, `state`에는 `selectedAsOf`, `preset`, `progUntil`, `dragged`, `hoverTime`, `markerRafPending`이 들어 있다.

### 예

```json
{"op":"selectFrame","payload":{"symbol":"A","candles":[{"time":"2026-01-01"}]},"tf":"W"}
=> {"ok":true,"result":{"source":null}}

{"op":"rangeStartIdx","frame":{"candles":[
  {"time":"2026-02-28"},{"time":"2026-03-03"},{"time":"2026-03-31"}]},
 "preset":"1M","timeZone":"Asia/Seoul"}
=> {"ok":true,"result":{"index":1,"invalidLatest":false,"invalidCandleTimes":0}}
```

## 4. 시간대와 달력

| 시간대 | 지원 로컬 연도 | 규칙 |
|---|---|---|
| `UTC` | 1..=9999 | 고정 +00:00 |
| `Asia/Seoul` | 1962..=2100 | +09:00, 1987-05-10~1987-10-11 및 1988-05-08~1988-10-09 DST 포함 |
| `America/New_York` | 1967..=2100 | 미 연방 DST 규칙. 1974-01-06·1975-02-23 시작, 1987~2006 4월 첫 일요일 시작, 2007+ 3월 둘째 일요일 시작, 종료는 2006까지 10월 마지막 일요일·2007+ 11월 첫 일요일 |

- `TimeZone::parse`는 위 세 이름만 받는다. `KST`, `EST`, `America/Chicago` 등은 `unsupported_time_zone` 오류다. 조용히 UTC로 바꾸지 않는다.
- 지원 범위 밖 로컬 연도, JavaScript Date 범위 밖 epoch는 `unsupported_local_year`/`out_of_range` 오류다.
- 문자열 날짜는 V8이 `"T00:00:00"`을 붙였을 때 받아들이는 `YYYY`, `YYYY-MM`, `YYYY-MM-DD`만 지원한다. `2026-02-30`은 3월 2일로 정규화하고, `2026-02-32`·`2026-13`·`2026-9-7`은 Invalid Date로 취급한다.
- 봄 DST 공백(2026-03-08 02:30 뉴욕)은 03:30으로 밀리고, 가을 중복(2026-11-01 01:30 뉴욕)은 이른 쪽(EDT)을 고른다. `setMonth`가 만든 공백/중복에도 같은 규칙을 적용한다.

## 5. 원본 대조와 재현

```sh
cd rust/chart-view
bash tools/run-oracle.sh          # 원본 2회 실행 → 전체 diff → cases/original.json
bash tools/run-oracle.sh --check  # 커밋된 사례와 재생성 결과 비교
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo fmt --check
```

`tools/oracle.mjs`는 원본 `chart-util.js`, `chart-layout.js`, `chart-first.html`의 실제 함수를 읽어 사례를 만든다. `initChart`/`zoom`/`asOfIdx`는 HTML에서 함수 본문을 추출해, DOM·차트 라이브러리·`ResizeObserver`·`requestAnimationFrame`을 최소 스텁으로 바꾼 `vm` 컨텍스트에서 실행한다. 원본을 두 번 실행해 전체 JSON을 `diff`하고, 그 결과만 `cases/original.json`으로 쓴다.

- 사례: 유틸 **509**(공통 53 + UTC·서울·뉴욕 각 152), 레이아웃 **14**, 상호작용 **54**.
- 소스 지문: `chart-util.js` `de57ac50…`, `chart-layout.js` `771b3ecb…`, `chart-first.html` `798374fa…` (전체 값은 `cases/original.json`의 `source`).
- 기존 `tests/chart_util_fixtures.js`, `tests/chart_layout_fixtures.js`, `tests/chart_viewport_fixtures.js`도 원본 그대로 통과한다. 뷰포트 픽스처의 "뷰포트가 관찰 라벨 표본을 바꾸지 않는다" 불변식은 `pickObsLabels` 시험과 200봉 합성 사례로 재현했다.

## 6. 빌드와 앱 통합

`chart-view`는 루트 작업공간에 등록되어 있다. `cargo test --offline --locked --manifest-path rust/Cargo.toml -p chart-view`로 재현한다. 작업공간 등록과 실제 화면 렌더러 연결은 서로 다른 단계다.

의존성은 `serde`/`serde_json`뿐이며, 이 환경의 `~/.cargo` 캐시에 있는 버전으로 `--offline` 빌드된다. 캐시에는 `chrono`/`iana-time-zone`은 있지만 `chrono-tz`가 없어, 외부 설치 없이 위 세 시간대 규칙을 직접 구현했다. `chrono`의 시스템 시간대 조회는 쓰지 않는다.

**WebAssembly 상태:** 이 환경에는 `wasm32-unknown-unknown` std 타깃이 설치되어 있지 않아 wasm 빌드를 검증하지 못했다. 코드는 OS·시계·파일·난수·DOM에 의존하지 않으므로 네이티브와 같은 소스로 wasm에 컴파일될 수 있게 작성했지만, 실제 wasm 컴파일·브라우저 로더·자동 생성 JS 연결은 이 작업의 검증 범위가 아니다. 설치·타깃 추가는 하지 않았다.

## 7. 검증한 것 / 검증하지 못한 것

검증함:

- 원본 JS를 UTC·서울·뉴욕에서 실행해 기록한 유틸 509개, 레이아웃 14개, 상호작용 54개 사례가 Rust JSON 결과와 일치.
- 원본 두 번 실행 전체 JSON `diff` 동일.
- 월말 overflow(3월 31일−1개월=3월 3일, 윤년 3월 31일−1개월=3월 2일, 5월 31일−1개월=5월 1일), 뉴욕 2026 봄 공백/가을 중복, 1967·1974·1975·1986·1987·2006·2007 경계, 서울 1987/1988 DST.
- 0/null/누락 구분, 숫자/문자열 strict equality, `validFrame(null)`의 `null` 반환, `selectFrame`의 주기 대체 금지.
- 레이아웃 경계(8px, 18px, 4px, 8px 여백), 선택 우선순위, 아이콘/텍스트 충돌, 순서.
- 클릭/드래그 5px/호버/화살표/Enter/줌/resize/보이는 범위/마커 예약 상태 전이.
- `cargo test --offline` 36개, `clippy -D warnings`, `fmt --check` 통과.

검증하지 못함:

- wasm 빌드·브라우저 실행·자동 생성 JS 로더. 타깃 미설치.
- 실제 차트 렌더러와의 픽셀/캔버스 측정 일치. 측정값은 호출자 주입이므로 실제 폰트/캔버스 결과는 이 크레이트가 보증하지 않는다.
- 2100년 이후 미래 규칙, 1967년 이전 뉴욕과 1962년 이전 서울. 지원 범위 밖은 오류로 처리한다.
- 성능, 메모리, 실제 시세 공급처, 개인 데이터, 기존 앱 통합.

## 8. 파일 지도

- `src/time.rs` — 달력, 시간대, `barDateVal`, `setMonth`
- `src/frame.rs` — 프레임 선택, 프리셋 인덱스, 관찰 전이/라벨
- `src/layout.rs` — 텍스트 배치/충돌/순서
- `src/interaction.rs` — 선택·호버·드래그·키보드·줌·resize 상태 전이
- `src/dispatch.rs` — JSON 디스패치
- `tests/oracle.rs` — 원본 대조
- `tests/typed_api.rs` — 독립 타입 API 시험
- `tools/oracle.mjs`, `tools/merge-cases.mjs`, `tools/run-oracle.sh` — 개발용 원본 기록기
- `cases/original.json` — 두 번 실행으로 고정한 원본 사례
- `BEHAVIOR.md` — 경계 동작 기록
