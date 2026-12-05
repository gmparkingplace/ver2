# task-60 서비스 정책 공개 접점

상태: 구현 전 공개 접점 확정. 독립 `[workspace]` crate `chart-service-policy`이며
라이브러리 이름은 `chart_service_policy`다. 제품 경로는 Python·JS·네트워크·DB·HOME·
사용자 환경을 읽지 않는다. 호출자가 루트와 환경 값을 명시적으로 주입한다.

이 단위는 `scripts/opt_in.py`, `scripts/sector_feature.py`, `scripts/market_cache.py:19`,
`scripts/pattern_service.py:72-90`, `scripts/monitor_service.py:20-21`,
`scripts/serve_dashboard.py:345-361`의 **설정 해석과 동의 정책**만 옮긴다. 실제 수집·
저장소 생성·감시 작업자·HTTP 응답 조립은 상위 단위가 맡는다. 원본 근거와 제외 범위는
[EVIDENCE.md](EVIDENCE.md), [SCOPE.md](SCOPE.md)에 따로 기록한다.

## 최초 공개 접점

```rust
use chart_service_policy::{
    Attachment, Env, Feature, PatternFamily, Policy, PolicyError, Provider, SectorGate,
    default_watch_rules, MONITOR_FOCUS_LIMIT, MONITOR_INPUT_LIMIT, MONITOR_SYMBOL_LIMIT,
};

let policy = Policy::new("/합성/루트", Env::new());
policy.shared_cache()?;                    // scripts/market_cache.enabled()
policy.sector_explorer_v2();               // scripts/sector_feature.enabled()
policy.provider_choice("D")?;              // serve_dashboard._provider_choice('D')
policy.sector_watch_gate()?;               // sector_watch._gate()
policy.monitor_start()?;                   // monitor_service.start_runtime() 조건
policy.patterns_http()?;                   // pattern_service.handle() 게이트 조건
```

- `Policy::new(root, env)`: 루트는 `.local.json`의 부모 폴더다. `env`는 호출자가 만든
  환경 스냅숏이며 프로세스 환경을 읽지 않는다. `Env::from_pairs`/`Env::set`으로 만든다.
- `Policy::opted_in(env_key, config_key)`: `opt_in.opted_in(root, env, key)`와 같은
  반환·예외 의미다. 환경값이 있으면 파일을 읽지 않고 `"1"`만 참이다. 파일이 없거나
  읽을 수 없거나 JSON이 아니면 거짓이다. 최상위 JSON이 객체가 아니면
  `PolicyError::Attribute`를 돌려준다.
- `Policy::feature(Feature)`: 아래 8개 스위치를 같은 의미로 읽는다. `Feature`는
  `env_key()`, `config_key()`를 제공한다.
- `Policy::shared_cache`, `horizontal_patterns`, `flag_patterns`, `triangle_patterns`,
  `structure_patterns`, `structure_evidence_v2`, `server_monitor`:
  각각 원본 함수 하나에 대응하는 편의 접점이다.
- `Policy::sector_explorer_v2() -> bool`: `sector_feature.enabled()`와 같다. 기본값이
  켜짐이고 최상위 비객체·읽기 오류·잘못된 JSON은 거짓, 파일 없음은 참이다. 이 함수는
  원본처럼 예외를 밖으로 내지 않는다(파서에 깊이 제한이 없다).
- `Policy::provider_choice(tf) -> Result<Provider, PolicyError>`: `tf == "H4"`일 때만
  `CHART_H4_PROVIDER`/`h4Provider`, 그 밖의 모든 문자열은
  `CHART_MARKET_PROVIDER`/`marketProvider`를 쓴다. 환경값이 있으면 파일을 읽지 않고
  정확히 `auto|toss|yfinance`일 때만 그 값, 아니면 `yfinance`다. 파일이 없거나 읽기
  실패·JSON 오류·비문자열 값이면 `yfinance`다. 최상위 JSON이 객체가 아니면
  `PolicyError::Attribute`다. 대소문자·공백·부분 일치는 인정하지 않는다.
- `Policy::sector_watch_gate()`: `sector_watch._gate()`의 우선순위 그대로
  `explorer-disabled` → `shared-cache-disabled` → `unsupported-provider-mode` →
  `None`을 돌려준다. 세 번째 판단은 `provider_choice("D")`다.
- `Policy::monitor_start()`: `monitor_service.start_runtime()`의 조건
  `serverMonitor && sharedMarketCache && (horizontal || flag || triangle)`을
  왼쪽부터 단락 평가한다. 작업자를 시작하지 않고 조건만 돌려준다.
- `Policy::monitor_http()`: `monitor_service.handle()`의 503 조건
  `serverMonitor && sharedMarketCache`를 같은 순서로 평가한다. 응답 봉투는 만들지 않는다.
- `Policy::patterns_http()`: `pattern_service.handle()`의 503 조건
  `(horizontal || flag || triangle || structure) && sharedMarketCache`를 같은 순서로
  평가한다. `feature-disabled`·세션·저장소 응답은 이 단위가 만들지 않는다.
- `Policy::pattern_family(PatternFamily)`: 가족별 스위치 하나를 읽는다.
- `Policy::pattern_attach_any()`: `pattern_service.attach()`의 조기 반환 조건
  `horizontal || flag || triangle || structure || structureEvidenceV2`를 같은 순서로
  단락 평가한다. 실제 부착 계획은 `chart-pattern-publish`의 `attach(enabled, shared_cache)`가
  맡는다.
- `Policy::yahoo_daily_required()`: `_provider_choice("D") == "yfinance"`다.
  `prepare_screener`의 409 조건과 `sector_watch`의 세 번째 게이트가 쓴다.
- `Policy::attachment(defer, shared) -> Attachment`: `_pattern_attachment`의 선택
  (`Deferred` → `pattern_async.attach`, `Shared` → `pattern_service.attach`,
  `EvidenceOnly` → `pattern_service.attach_evidence`)을 그대로 돌려준다.
- `default_watch_rules(triangles) -> Vec<&'static str>`: 감시 항목에 규칙이 없을 때의
  기본값을 원본 저장 형태(정렬된 `flag`, `horizontal`, 필요하면 `triangle`)로 돌려준다.
  `Policy::default_watch_rules()`는 삼각수렴 스위치를 직접 읽는다.
- `MONITOR_INPUT_LIMIT = 100`, `MONITOR_SYMBOL_LIMIT = 20`, `MONITOR_FOCUS_LIMIT = 3`:
  원본 `monitor_service.watch_items`/`configure`의 한도 상수다.

## 스위치 표

| `Feature` | 환경 변수 | `.local.json` 키 | 기본 | 비고 |
|---|---|---|---|---|
| `SharedCache` | `CHART_SHARED_CACHE` | `sharedMarketCache` | 꺼짐 | `true`만 참 |
| `ServerMonitor` | `CHART_SERVER_MONITOR` | `serverMonitor` | 꺼짐 | `true`만 참 |
| `HorizontalPatterns` | `CHART_HORIZONTAL_PATTERNS` | `horizontalPatterns` | 꺼짐 | `true`만 참 |
| `FlagPatterns` | `CHART_FLAG_PATTERNS` | `flagPatterns` | 꺼짐 | `true`만 참 |
| `TrianglePatterns` | `CHART_TRIANGLE_PATTERNS` | `trianglePatterns` | 꺼짐 | `true`만 참 |
| `StructurePatterns` | `CHART_STRUCTURE_PATTERNS` | `structurePatterns` | 꺼짐 | `true`만 참 |
| `StructureEvidenceV2` | `CHART_STRUCTURE_EVIDENCE_V2` | `structureEvidenceV2` | 꺼짐 | `true`만 참 |
| `SectorExplorerV2` | `CHART_SECTOR_EXPLORER_V2` | `sectorExplorerV2` | 켜짐 | JSON `false`만 끔 |

환경 변수는 값이 존재하기만 하면 파일보다 우선한다. 빈 문자열, `"0"`, `"true"`,
`"01"`은 모두 거짓이고 `"1"`만 참이다. 환경 변수 값이 UTF-8이 아니면 `"1"`이 아니다.

## 오류와 파일

- `PolicyError`는 원본의 처리되지 않는 `AttributeError` 하나만 표현한다.
  `python_type()`은 `list`/`NoneType`/`int`/`float`/`bool`/`str`이고
  `message()`는 `'<type>' object has no attribute 'get'`이다. `Display`는 메시지다.
- 파일 없음·읽기 실패·잘못된 UTF-8·잘못된 JSON은 위 표의 기본값/거짓으로 처리한다.
  최상위 JSON이 객체가 아니면 `opted_in`/`provider_choice`는 오류, `sector_explorer_v2`는
  거짓이다.
- JSON은 CPython `json.loads`의 기본 동작을 따른다. 중복 키는 마지막 값, `NaN`/
  `Infinity`/`-Infinity` 허용, 앞 BOM 거절, 문자열 제어 문자 거절, 임의 정밀도 정수,
  이스케이프된 키·문자열 해독을 포함한다. 깊이 제한은 두지 않는다(반복 파서).
- 호출은 `.local.json`을 읽기만 한다. 파일·폴더를 만들거나 고치지 않는다.

## 의도적으로 옮기지 않은 것

- `market_cache.services()`, `monitor_service.services()`, `start_worker()`,
  `pattern_service.handle()`의 응답·저장소·세션 처리.
- 감시 목록 `watch_items`의 정규화·검증 저장, `configure`/`control`, `monitor|settings-v1`.
- `sector_watch`의 상태 파일(`logs/sector-etf-watch.json`) 읽기·쓰기·잠금·수집.
- `toss_market.credentials_path`의 자격 증명 파일 경로와 토스 인증.
- 실제 자동 갱신·공급처·네트워크·설치·서버 실행.

이 단위는 위 기능들이 **어떤 동의와 설정으로 허용되는가**만 제공한다. 저장·수집·HTTP
동작은 각 상위 단위가 이 접점을 호출해 구현한다.
