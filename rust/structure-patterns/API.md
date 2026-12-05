# 공개 API

```rust
pub fn analyze(
    candles: &serde_json::Value,
    params: chart_pattern_engine::JsonParams<'_>,
) -> Result<serde_json::Value, String>
```

`JsonParams`는 `symbol`, `timeframe`, `confirmed_through`, `provisional`, `levels`, `profile`을
받는다. `candles`는 봉 객체 배열이다. 반환은 원본 `structure_patterns.analyze`와 같은 키 순서의
JSON 객체다.

## 입력

| 필드 | 의미 |
|---|---|
| `candles` | `time`·`open`·`high`·`low`·`close`·`volume` 객체 배열. 일봉은 `YYYY-MM-DD`, 분봉은 양의 정수 초 |
| `symbol` | 종목 문자열. 코인 판별과 사건 식별자에 쓰인다 |
| `timeframe` | `D`, `M5`, `M15`, `M30`, `H1`, `H2`, `H4` |
| `confirmed_through` | 확정 기준 시각. `null`이면 확인하지 않는다. 봉 시각과 같은 값이어야 한다 |
| `provisional` | 원본 구조 엔진은 읽지 않는다 |
| `levels` | 원본 구조 엔진은 읽지 않고 결과 `levels`는 `{}`다 |
| `profile` | `balanced` 또는 `legacy` |

## 결과

```text
symbol, timeframe, ruleVersion, levels, configId, confirmedThrough, timeline, events
```

결측 구간이 나뉘면 `segmentCount`, `dataWarnings`가 뒤에 붙는다(`warning`은 `code`,
`previous`, `next`, `missingBars`).

- `timeline[]`: `barTime`, `confirmed`, `status`, `patterns[]`.
  `status`는 `ready` 또는 `insufficient-data`(패턴이 없고 30봉 미만)다.
- `timeline[].patterns[]`: 확인된 구조를 `confirm_bars`(10) 동안 고정 표시한 객체다.
- `events[]`: 확인 사건. `patterns`와 같은 필드에 `eventType:"confirmed"`,
  `confirmedBarTime`, `eventId`가 붙고, 일봉이 아니면 `timeframe`이 붙는다.

패턴·사건 객체의 필드 순서:

```text
patternId, type, direction, ruleVersion, anchorTime, structureStartTime,
discoveredTime, neckline, peakPrices, peakTimes, atr14Previous, peakToleranceAtr,
headExcessAtr, structureBars, status, barTime, close, boundary, triggerPrice,
invalidationPrice, geometry, rvol20Previous, volumeEvidence
```

`geometry`는 `kind`와 `points[]`(시각·가격)다. 위쪽 극점 경로를 왼쪽에서 오른쪽으로 그은 뒤
목선을 오른쪽에서 왼쪽으로 되돌린다. `type`은 `double-top`, `double-bottom`,
`head-shoulders`, `inverse-head-shoulders` 중 하나다.

`ruleVersion`·`configId`는 `structure-{tf}-v{1|2|3}`이다. H4·balanced만 v3이고 나머지는
감도 버전을 쓴다.

## 오류

원본의 검사 순서를 따른다. 문구는 `String`이다.

| 문구 | 원본 대응 |
|---|---|
| `unsupported-pattern-timeframe` | 지원하지 않는 주기 |
| `unknown-pattern-profile` | `legacy`·`balanced` 밖의 감도 |
| `invalid-bar-order` | 시각 형식·순서·분봉 `missingBarsBefore` 오류 |
| `invalid-ohlcv` | 가격·거래량 범위 오류 |
| `invalid-confirmed-cutoff` | 확정 기준 시각이 봉에 없음 |
| `invalid-row` | 비객체 봉(공용 입구 표기) |
| `missing-field:<이름>` | 봉 필드 누락(공용 입구 표기) |
| `invalid-date` | 일봉 문자열 파싱 실패(공용 입구 표기) |
| `non-finite-result` | 결과 수가 유한하지 않음 |
| 그 밖의 직렬화 오류 문구 | 개정 지문 재료가 유한 JSON이 아님 |

원본 CPython은 비객체 봉·필드 누락·날짜 파싱에서 `TypeError`/`KeyError`/`ValueError` 원문을
올린다. 이 단위는 공용 `chart-pattern-profiles::run`이 정한 표기를 그대로 받는다. 차이는
[VERIFICATION.md](VERIFICATION.md)에 기록했다.

## 의존 경계

- `chart-pattern-engine`: 봉 해석, `Timeframe`, `BarTime`, `atr14`, `pivots`, `volume_evidence`
- `chart-pattern-profiles`: `run`, `Thresholds`(구조 감도는 `Thresholds::structure`)
- `chart-market-store::revision`: 원본 `market_store.revision`과 같은 개정 지문
- `chart-json-compat`(시험 전용): 원본 JSON 표기와 바이트 비교

`pattern-api` 저장 키·HTTP·표시 창은 이 크레이트에 없다.
