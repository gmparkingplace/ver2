# task-60 원본 근거와 호출 그래프

기준 작업 트리: `git rev-parse HEAD` = `140f46f3c9067c986210ca1af18f350a8097028e`의
개발본. 아래 파일은 **읽기만** 했고 수정하지 않았다. 작업 트리는 이미 다른 작업의 수정이
있었으므로 HEAD가 아니라 작업 시작 시점의 파일 내용을 기준으로 삼았다.

## 대상 함수

| 원본 | 함수 | Rust 접점 |
|---|---|---|
| `scripts/opt_in.py:6-13` | `opted_in(root, env, key)` | `Policy::opted_in`, 7개 `opted_in` 스위치 |
| `scripts/sector_feature.py:9-18` | `enabled()` | `Policy::sector_explorer_v2` |
| `scripts/market_cache.py:19-20` | `enabled()` | `Policy::shared_cache` |
| `scripts/pattern_service.py:72-90` | `enabled`·`flags_enabled`·`triangles_enabled`·`structures_enabled`·`structure_evidence_v2_enabled` | `Policy::{horizontal_patterns, flag_patterns, triangle_patterns, structure_patterns, structure_evidence_v2}`, `Feature` |
| `scripts/monitor_service.py:20-21` | `enabled()` | `Policy::server_monitor` |
| `scripts/serve_dashboard.py:345-361` | `_provider_choice(tf='D')` | `Policy::provider_choice`, `Provider` |
| `scripts/sector_watch.py:128-136` | `_gate()` | `Policy::sector_watch_gate`, `SectorGate` |
| `scripts/monitor_service.py:274-277` | `start_runtime()` 조건 | `Policy::monitor_start` |
| `scripts/monitor_service.py:280-289` | `handle()`의 동의 503 조건 | `Policy::monitor_http` |
| `scripts/pattern_service.py:350` | `handle()`의 동의 503 조건 | `Policy::patterns_http` |
| `scripts/pattern_service.py:313-330` | `attach()`의 조기 반환·가족별 분기 | `Policy::pattern_attach_any`, `pattern_family` |
| `scripts/serve_dashboard.py:477-482` | `_pattern_attachment` | `Policy::attachment`, `Attachment` |
| `scripts/serve_dashboard.py:382-386` | `prepare_screener`의 provider 409 | `Policy::yahoo_daily_required` |
| `scripts/monitor_service.py:52-55, 62` | 규칙 없는 감시 항목의 기본값·정렬 | `default_watch_rules`, `Policy::default_watch_rules` |
| `scripts/monitor_service.py:39, 107, 147` | 감시 한도 100/20/3 | `MONITOR_*` 상수 |

원본 파일 SHA-256(작업 시작 시점):

```
7401c68ae87bc31e13b4756def74d8494576fc67de837cc4d610d226ac7fe762  scripts/opt_in.py
2dd83b7ac17fa11d72e1f770b2b4e4c137098556654b11e58340cb5cd1c4604e  scripts/sector_feature.py
0d9f078e95f1571111bc34b3e31e78005822246cd57011427640b967b4a1d43b  scripts/market_cache.py
70683fa92b400de1c1300de301972f00068ff78fa5d764bdd4e16649583ef2ef  scripts/pattern_service.py
7dafc9e175727873995cad86815228e164b02e68e453b3c0bd6c309793816814  scripts/monitor_service.py
6348fb29c7ee2d6dc83181790b4642e50a1e92c8ccf5b9006d237eedd4e26293  scripts/serve_dashboard.py
0457a9286988fbe98d9c5e3348ad9931a84272461edd93a32fdf267e5ed2a1cc  scripts/sector_watch.py
8074b0886c1ce7eadd89d157f273cc0c814de52fcd09795ad51897f3a96cdb8e  scripts/analysis_jobs.py
```

## 공통 설정 읽기 의미

`opt_in.opted_in`은 다음 순서다.

1. `os.environ.get(env)`가 `None`이 아니면 파일을 읽지 않고 `value == '1'`을 돌려준다.
   빈 문자열, `0`, `true`, `01`, 공백이 있는 값, UTF-8이 아닌 값은 모두 거짓이다.
2. 아니면 `(root/'.local.json').read_text()`를 `json.loads`로 읽고 `.get(key)`을 본다.
3. `OSError`(파일 없음·권한·디렉터리 등)와 `ValueError`(JSON 오류·UTF-8 디코드 오류)는
   거짓이다.
4. 최상위 JSON이 객체가 아니면 `.get`의 `AttributeError`가 **잡히지 않고 밖으로 나간다**.
   `null`→`NoneType`, `[]`→`list`, `1`→`int`, `1.0`→`float`, `true`→`bool`,
   `"x"`→`str` 메시지를 보존한다.
5. 객체에서 키가 없거나 값이 `true`가 아니면 거짓이다. JSON 숫자 `1`, 문자열 `"1"`,
   `null`은 참이 아니다. 중복 키는 마지막 값이 이긴다. `NaN`/`Infinity`도 값으로 읽는다.

`sector_feature.enabled`는 같은 파일을 읽지만 다음이 다르다.

- 환경값이 있으면 `== '1'`만 참이다.
- `FileNotFoundError`는 **참**(기본 켜짐)이다.
- 그 밖의 `OSError`, `ValueError`, `AttributeError`는 거짓이다.
- 키가 없거나 `null`·`0`·`"false"`·`NaN`이면 `is not False`이므로 참이다. JSON `false`만
  끈다.
- 최상위 비객체는 `AttributeError`를 잡아 거짓이다.

`serve_dashboard._provider_choice(tf)`는 다음 순서다.

1. `tf == 'H4'`일 때만 `CHART_H4_PROVIDER`/`h4Provider`, 그 밖의 모든 문자열은
   `CHART_MARKET_PROVIDER`/`marketProvider`다. `M5`,`M15`,`M30`,`H1`,`H2`,`W`,`M`,
   소문자 `h4`, 빈 문자열은 모두 일봉 키를 쓴다.
2. 환경값이 있으면 파일을 읽지 않는다. 값이 정확히 `auto`,`toss`,`yfinance`일 때만 그
   값이고 아니면 `yfinance`다. 대소문자·공백·부분 일치는 인정하지 않는다.
3. 파일이 없거나 읽기 실패·JSON 오류면 `None`으로 두고 `yfinance`다.
4. 최상위 비객체면 잡히지 않는 `AttributeError`다.
5. 객체에서 값이 문자열 `auto|toss|yfinance`가 아니면 `yfinance`다. 숫자·불리언·`null`·
   배열·객체는 모두 기본값이다.

재현 기록은 [oracle/original-1.json](oracle/original-1.json)과
[oracle/original-2.json](oracle/original-2.json)이며 두 번의 실행이 바이트 단위로 같다.
각 사례의 `files.before`/`after`는 호출 전후의 임시 루트 트리 해시이고 모두 같다.

## 스위치

| 기능 | 환경 변수 | 키 | 기본 | 원본 |
|---|---|---|---|---|
| 공유 캐시 | `CHART_SHARED_CACHE` | `sharedMarketCache` | 꺼짐 | `market_cache.py:19` |
| 서버 감시 | `CHART_SERVER_MONITOR` | `serverMonitor` | 꺼짐 | `monitor_service.py:20` |
| 수평 패턴 | `CHART_HORIZONTAL_PATTERNS` | `horizontalPatterns` | 꺼짐 | `pattern_service.py:72` |
| 플래그 | `CHART_FLAG_PATTERNS` | `flagPatterns` | 꺼짐 | `pattern_service.py:76` |
| 삼각수렴 | `CHART_TRIANGLE_PATTERNS` | `trianglePatterns` | 꺼짐 | `pattern_service.py:80` |
| 구조 패턴 | `CHART_STRUCTURE_PATTERNS` | `structurePatterns` | 꺼짐 | `pattern_service.py:84` |
| 구조 근거 v2 | `CHART_STRUCTURE_EVIDENCE_V2` | `structureEvidenceV2` | 꺼짐 | `pattern_service.py:88` |
| 섹터 탐색 v2 | `CHART_SECTOR_EXPLORER_V2` | `sectorExplorerV2` | 켜짐(파일 없음) | `sector_feature.py:9` |

## 게이트 순서

### `sector_watch._gate()` (`sector_watch.py:128-136`)

```
sectorExplorerV2 == false          -> 'explorer-disabled'
sharedMarketCache == false         -> 'shared-cache-disabled'
_provider_choice('D') != 'yfinance'-> 'unsupported-provider-mode'
그 밖                             -> None
```

섹터 탐색 스위치가 비객체 파일에서 거짓이면 캐시·공급처를 읽지 않고 바로
`explorer-disabled`다. 섹터가 참인데 캐시 파일이 비객체면 `AttributeError`가 나고,
캐시가 참인데 공급처 파일이 비객체면 `AttributeError`다. `provider_choice`는 `'D'`만
쓴다.

### `monitor_service.start_runtime()` (`monitor_service.py:274-277`)

```
serverMonitor && sharedMarketCache && (horizontal || flag || triangle)
```

`and`/`or`의 단락 평가 순서를 그대로 지킨다. 구조 패턴과 구조 근거 v2는 이 조건에
없다. 감시 HTTP(`handle`)는 `serverMonitor && sharedMarketCache`만 본다
(`monitor_service.py:287`). 두 경우 모두 같은 503 `server-monitor-disabled`다.

### `pattern_service.handle()` (`pattern_service.py:350`)

```
(horizontal || flag || triangle || structure) && sharedMarketCache
```

구조 근거 v2는 이 게이트에 없다. 네 가족이 모두 꺼져 있으면 캐시 파일을 읽지 않는다.
`/api/patterns`의 가족별 `feature-disabled`와 `supported` 판정은 상위 단위가 맡는다.

### `pattern_service.attach()` (`pattern_service.py:313-330`)

조기 반환은 `horizontal || flag || triangle || structure || structureEvidenceV2`다.
이후 가족별로 `enabled`를 **다시** 읽고, 켜져 있으면 `market_cache.enabled()`를 다시
읽는다. 이 단위는 조기 반환 조건(`pattern_attach_any`)과 가족별 스위치
(`pattern_family`)만 제공하며 실제 부착·계산은 `chart-pattern-publish`의
`attach(enabled, shared_cache)`가 맡는다.

### `_pattern_attachment` (`serve_dashboard.py:477-482`)

```
defer_patterns == true  -> pattern_async.attach
shared == true          -> pattern_service.attach
그 밖                   -> pattern_service.attach_evidence
```

`defer_patterns`가 참이면 `shared`와 무관하게 비동기 부착이다.

### `prepare_screener` (`serve_dashboard.py:382-386`)

`_provider_choice('D') != 'yfinance'`이면 409 `unsupported-provider-mode`다.
`yahoo_daily_required`가 이 조건의 앞부분이다.

## 호출 그래프 소비 지점

- 공유 캐시: `analysis_jobs.py:90`, `monitor_service.py:276,287`,
  `pattern_async.py:32`, `pattern_service.py:320,350`, `provider_budget.py:23`,
  `screener_data.py:165`, `sector_explorer.py:712`, `sector_watch.py:132`,
  `serve_dashboard.py:390,398,422,497,514,563,589,600,853,913`(일부는 동작 분기).
- 패턴 스위치: `pattern_service.py:313-330,350,367`,
  `monitor_service.py:52,75,185,276`.
- 섹터 스위치: `sector_screener.py:54`(v2 목록 선택), `sector_watch.py:130`,
  `serve_dashboard.py:695`(404 `sector-explorer-disabled`).
- 감시 스위치: `monitor_service.py:274,287`, `serve_dashboard.py:905,913`(종료).
- 공급처 선택: `serve_dashboard.py:384,411,467`(`_market_source`),
  `sector_watch.py:134`, `sector_explorer.py`의 `_provider_choice` 인자.
- 감시 기본 규칙·한도: `monitor_service.py:38-65,103-112,147`.

`analysis_jobs.py:90`의 `shared-cache-disabled` 응답, `pattern_service.py:350`의
`patterns-disabled`, `serve_dashboard.py:695`의 `sector-explorer-disabled`는 HTTP
봉투이며 이 단위는 불리언/사유만 돌려준다. 상위 라우터가 봉투를 만든다.

## 코인·시장·시간 가정

이 단위는 종목 종류·시장·시간대를 **판단하지 않는다**.

- `provider_choice`는 `tf`가 정확히 `"H4"`인지만 본다. 코인·주식·지수·시장 구분은
  없다. `M5`~`H2`도 일봉 키를 쓴다.
- `sector_watch_gate`는 원본처럼 `provider_choice("D")`를 호출한다. 시장 세션·거래일·
  시간대는 보지 않는다.
- `monitor_start`/`monitor_http`에는 주기 인자가 없다. 감시 대상은 주식 일봉이라는
  상위 `watch_items`의 제약이지 이 게이트의 조건이 아니다.
- `patterns_http`는 요청의 가족 스위치와 캐시만 본다. `pattern_service.supported`의
  코인·지수·주기 판정은 `chart-pattern-api`가 맡는다.
- 감시 기본 규칙은 시장과 무관하게 `flag`,`horizontal`(,`triangle`)이다.
