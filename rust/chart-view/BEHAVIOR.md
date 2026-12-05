# 경계 동작 기록

원본은 JavaScript이므로 `undefined`/`null`/`0`/문자열/숫자가 서로 다르게 동작한다. 이 크레이트는 관찰 가능한 차이를 유지하고, JSON에서 표현할 수 없는 `undefined`만 `null`로 접는다.

## 1. 시간 값

| 입력 | `barDateVal` | 비고 |
|---|---|---|
| 숫자 `0` | `0` | 유효. 모든 시간대에서 동일 |
| 숫자 `-1` | `-1000` | 초 단위 |
| 숫자 `1.5` | `1500` | 초 단위, `TimeClip` 정수 |
| 숫자 `NaN`/`Infinity` | Invalid | `valid:false` |
| `null` | Invalid | `new Date("nullT00:00:00")` |
| 누락 | Invalid | `new Date("undefinedT00:00:00")` |
| `true` | Invalid | 불리언은 날짜가 아님 |
| `"2026"` | 2026-01-01 로컬 자정 | V8 허용 형식 |
| `"2026-09"` | 2026-09-01 로컬 자정 | V8 허용 형식 |
| `"2026-09-07"` | 로컬 자정 | 시간대별 epoch 다름 |
| `"2026-02-30"` | 2026-03-02 | `MakeDay` 정규화 |
| `"2026-02-32"` | Invalid | 일 32 거부 |
| `"2026-13"` | Invalid | 월 13 거부 |
| `"2026-9-7"` | Invalid | 2자리 아님 |
| `"2026-09-07T12:00:00"` | Invalid | 원본이 `T00:00:00`을 덧붙임 |

숫자/문자열 구분은 `bidxOf`의 `===`에도 그대로 적용된다. `time: 0`과 `time: "0"`은 다른 봉이다.

## 2. `Date#setMonth`와 DST

JavaScript는 월을 바꾼 뒤 일(day)을 그대로 두고, 그 달에 없는 날짜를 다음 달로 넘긴다.

| 로컬 최신 봉 | 프리셋 | 시작 | 결과 |
|---|---|---|---|
| 2026-03-31 | 1M | 2026-03-03 | 2월 31일이 3월 3일로 넘어감 |
| 2024-03-31 | 1M | 2024-03-02 | 윤년 2월 31일 → 3월 2일 |
| 2026-05-31 | 1M | 2026-05-01 | 4월 31일 → 5월 1일 |
| 2026-04-08 02:30 뉴욕 | 1M | 2026-03-08 03:30 | 봄 공백을 1시간 앞으로 |
| 2026-12-01 01:30 뉴욕 | 1M | 2026-11-01 01:30 EDT | 가을 중복은 이른 쪽 |

시간대 경계:

- `America/New_York` 2026-03-08 02:00 EST → 03:00 EDT. 02:30은 존재하지 않는다.
- `America/New_York` 2026-11-01 02:00 EDT → 01:00 EST. 01:30은 두 번 존재하며 JavaScript는 이른(EDT) 쪽을 고른다.
- `Asia/Seoul` 1987-05-10 02:00 → 03:00, 1987-10-11 03:00 → 02:00, 1988-05-08 02:00 → 03:00, 1988-10-09 03:00 → 02:00.
- `UTC`는 고정이다.

지원 범위 밖은 조용히 다른 시간대로 대체하지 않고 오류다.

## 3. 프레임

- `validFrame(null)`은 JavaScript에서 `null`을 돌려준다(`false`가 아님). JSON 디스패치는 그대로 `null`을 돌려준다. 타입 API의 `valid_frame`은 렌더러용 불리언이다.
- `validFrame({symbol:"A", candles:[]})`는 `false`.
- `validFrame({symbol:1, candles:[{}]})`는 `false` — `symbol`은 문자열이어야 한다.
- `selectFrame(payload, "W")`는 `payload.weekly || null`; 없으면 `null`이고 일봉으로 대체하지 않는다.
- `payload.tf === tf`이면 루트 프레임을 쓴다. `M5` 등은 호출자가 넘긴 `intraday`가 있으면 그것을 우선한다.
- `latestTime`은 봉 배열이 비면 `null`, 마지막 봉에 `time`이 없으면 `undefined`(JSON에서는 `null`)이다.
- `rangeStartIdx`:
  - `ALL`은 날짜를 읽지 않고 0.
  - 빈 봉은 0.
  - 알 수 없는/누락된 프리셋은 3개월.
  - `1M/3M/6M/1Y`만 명시 매핑.
  - 최신 봉 날짜가 Invalid면 0과 `invalidLatest:true`; 날짜가 Invalid인 다른 봉은 비교에서 빠지고 `invalidCandleTimes`에 센다.
  - 지원 범위 밖 실제 날짜는 오류.

## 4. 관찰 라벨

- `obsTransitions`는 배열 항목이 객체가 아니거나 `statusId`가 falsy(`""`, `0`, `false`, `null`, 누락)이면 건너뛰고 이전 상태를 갱신하지 않는다.
- `statusId`는 strict equality로 비교한다. 숫자 `1`과 문자열 `"1"`, `1`과 `true`는 다르다.
- `pickObsLabels`는 전체 시계열 전이를 12봉 이상 간격으로 고정 표본화한다. 선택 봉은 표본을 옮기지 않고 추가만 한다.
- 200봉 교대 상태에서 고정 표본은 17개이고, 선택 197봉을 더해도 나머지 표본은 그대로다.
- `selectedIndex`가 범위를 벗어나면 추가하지 않는다. 음수는 원본에서도 추가되지 않는다.
- 출력 `m`은 원본 배열 항목 참조다. 항목이 `null`이면 `null`; JSON에서 `undefined`는 `null`.

## 5. 레이아웃

- 후보: `x`가 유한하고 `8 <= x <= width-8`.
- 우선순위: 선택 봉 +4, `shape !== "circle"` +2. 동률은 원본 인덱스 오름차순.
- 같은 레인에서 아이콘 간격 `< 18`이면 뒤 후보를 버린다.
- 텍스트 반폭: `measure(text)/2 + 6`; `left < 4` 또는 `right > width-4`면 생략.
- 같은 레인 텍스트 상자끼리 `left < 기존.right+8 && right > 기존.left-8`이면 생략.
- 같은 레인 다른 아이콘이 `left-8 <= icon.x <= right+8`이면 생략. 자기 아이콘은 제외.
- 최종 마커는 원본 인덱스 오름차순; 아이콘/상자는 우선순위 처리 순서.
- `selectedTime`이 누락(`undefined`)이면 `time`이 누락된 마커와 `===`로 일치한다.
- 레인(`position`)이 누락된 마커끼리는 같은 레인이다.
- 측정값이 없거나 비유한 값이면 명시적 오류. 원본의 `NaN` 상자 동작을 복제하지 않는다.
- 텍스트가 문자열/null/누락이 아니면 명시적 오류. 원본의 숫자 텍스트 암묵 변환을 복제하지 않는다.

## 6. 상호작용

- `pointerdown`: 시작점 저장, `dragged=false`.
- `pointermove`: 시작점이 있고 유클리드 거리 `> 5`이면 `dragged=true`; 정확히 5는 드래그 아님.
- `pointerup`: 시작점만 지우고 `dragged`는 유지.
- `pointercancel`: 시작점을 지우고 `dragged=true`.
- `click`: `dragged`이거나 `time`이 falsy(`0`, `""`, `null`, 누락)이면 무시. 프레임에 같은 `time`이 있어야 선택; `renderAll(false)`.
- 선택 값이 `0`이면 `asOfIdx`는 최신 봉으로 본다(JavaScript falsy). 그러나 값 자체는 0으로 보존된다.
- `crosshair`: 프레임/시간이 없거나 falsy면 `paintSelLine`+`restoreObsPreview`; 봉을 찾으면 `paintCandleReadout("미리보기")`; 못 찾으면 `paintSelLine`. 선택/판단은 바꾸지 않는다.
- `ArrowLeft/Right`: 선택 인덱스를 0..len-1로 clamp하고 선택 봉을 옮긴 뒤 `renderAll(false)`.
- `Enter`: 선택을 바꾸지 않고 `btnGrounds.click()`; `preventDefault`.
- `zoom`: `center=(from+to)/2`, `half=(to-from)/2*factor`; clamp 없음.
- `resize`: `progUntil = max(progUntil, now+300)`, 높이는 `Math.round`, 폭은 그대로, 논리 범위 복원, 마커 예약.
- `visibleTimeRangeChange`: `now < progUntil`이거나 봉이 없으면 `renderMarkers`만; 아니면 프리셋을 `custom`으로 바꾸고 `paintPreset`+`renderMarkers`.
- `visibleLogicalRangeChange`/`sizeChange`: `scheduleMarkers`; 이미 예약됐으면 무시.
- `flushMarkers`: 예약이 있으면 해제하고 `renderMarkers`.
- `applyPresetRange`: `custom`이면 무시; `ALL`은 `fitContent`; 그 외는 `rangeStartIdx`의 봉에서 마지막 봉까지 `setVisibleRange`; `progUntil=now+1500`.

## 7. 명시적 오류

다음은 원본의 암묵 변환/예외를 조용히 흉내 내지 않고 오류로 드러낸다.

- 알 수 없는 시간대, 지원 범위 밖 로컬 연도, JavaScript Date 범위 밖 epoch
- 프레임의 `weekly`/`monthly`/`h4`/`intraday`가 truthy이지만 객체가 아님
- 마커가 객체가 아님, 마커 텍스트가 문자열/null/누락이 아님
- 텍스트 폭/좌표 개수 불일치, 텍스트 폭 누락
- `selectedIndex`가 정수가 아님(음수는 원본처럼 선택 없음)
- 상호작용 이벤트의 알 수 없는 `type`
- `frame.candles`가 배열이 아님, 봉이 객체가 아님

이 목록은 원본 대조 사례에서 제외한 입력이 아니라, 원본이 `NaN`/`TypeError`/암묵 변환으로 흘려보내는 영역을 제품 경계에서 명시적으로 만든 것이다. 지원 대상 입력(차트가 실제로 만드는 숫자/문자열 봉, 문자열 레인, 문자열 텍스트)은 원본과 일치한다.
