# Yahoo 공개 시세 수집 경계

독립 `[workspace]`인 `chart-yahoo-fetch`다. 기존 앱이나 설치본에는 연결하지 않았다. 순수 Rust `reqwest` + `rustls` + 내장 공개 인증서로 HTTPS를 호출하며 OpenSSL·시스템 패키지 설치가 필요 없다. 새 의존성 내려받기와 빌드만 수행했다.

## 공개 API

- `normalize_symbol`, `timezone`, `Timeframe::{parse,spec,minutes,tail}`: 기존 종목 별칭·한국 6자리 코드·UTC/미국/한국 시간대와 주기 매핑.
- `Client::{new,chart_url,fetch,fetch_url}`, `ClientOptions`, `FetchResponse`, `Attempt`: HTTPS 원문 수집과 시도 기록. `fetch_url`은 Yahoo 두 호스트의 HTTPS와 합성 시험 루프백 HTTP만 허용하며 8734/8735와 토스 주소를 차단한다.
- `parse_chart`, `ParsedChart`, `SourceBar`, `daily_bars`, `source_bars`: chart 경로 파싱, 조정계열, 배당·분할, 날짜 변환. 정렬은 안정 정렬이며 중복·결측은 숨기지 않는다.
- `to_weekly`, `to_monthly`, `to_intraday`: W-FRI, 월말 달력일, 현지 거래일별 첫 원천봉 기준의 5/15/30/60/120/240분 집계. UTC는 자정 기준. 월봉은 원본대로 첫 관측일이 01일이 아니면 첫 달을 버리며 `droppedIncompleteFirst`, `dailyBars`, `monthlyBars` 세 메타를 반환한다. 주식 월초가 휴장이어도 이 원본 규칙을 바꾸지 않았다.
- `latest_valid_segment`: 원본의 4자리 반올림 후 OHLCV 검사와 마지막 오류 이후 연속 구간만 유지하는 정책. 오류 뒤 최소 이력 부족·최신 봉 오류·중복 날짜는 거부한다.
- `indicator_frame`, `build_frame`: 기존 `core::producer`의 지표·신호를 재사용하며 원본 `frame`의 `fib`, `levels`까지 반환한다. `build_frame`은 초기 불완전 세션 제거, 분봉 끝 자르기, 누락 버킷 표시, 기준 메타·확정 메타를 조립한다. 기존 `lookup`의 일·주·월 중첩 응답 또는 화면 API 전체를 대체하는 함수는 아니다.
- `judgment_metadata`: 기존 `market-calendar`에 직접 위임. 종료 후 30분뿐 아니라 그 뒤 실제 원천 재조회 시각이 필요하다. `marketAsOf`/`sourceDate`와 `lastConfirmedTime`은 분리한다.
- `trim_first_session`, `annotate`: 정규장 달력으로 부분 첫날과 누락 버킷을 판정한다. DST·단축장·휴장에 임의 봉을 만들지 않는다.
- `market_context`, `intraday_status`: VIX 종가를 인자로 받는 순수 맥락과 Yahoo 경로의 수집 진행 미확인 응답. VIX 추가 실제 요청은 하지 않았다.
- `snapshot_key`, `cached_lookup`: 기존 `market-store` 키·WAL과 `market-cache` 조회·대기열을 재사용하는 선택 접점이다. 이미 열린 캐시와 클라이언트를 명시적으로 받아야 한다. 사용자 DB를 찾거나 열지 않는다. 캐시 접점은 컴파일·키 시험만 했으며 실제 저장 왕복은 미검증이다.

### 조회 매핑

| 주기 | 원천 interval | range | 파생 |
|---|---|---|---|
| D/W/M | 1d | 3y | 일봉에서 주·월 집계 |
| M5 | 5m | 60d | 5분 |
| M15 | 15m | 60d | 15분 |
| M30 | 30m | 60d | 30분 |
| H1/H2/H4 | 60m | 6mo | 60/120/240분 |

`auto_adjust=False` 원천을 받아 `AdjClose/Close`를 OHLC에 적용하며 거래량은 조정하지 않는다. 종가가 0이면 계수 1, 계수 NaN이면 1, 조정종가 자체 결측은 결측으로 남긴다. 분봉에 조정종가가 없으면 원종가를 사용하지만 `factor_known=false`다. 원본 `fetch_snapshot.fetch_raw`의 고정 시작일은 연구용 스냅샷 계약이고, 제품 조회 기간은 `serve_dashboard`를 따른다.

### 통신 정책

사용자 에이전트는 `Mozilla/5.0 (compatible; ChartAssistantVerification/0.1; public-market-data)`다. 기본 전체 요청·본문 제한 20초, 최대 본문 16MiB, 최대 2시도다. 프로세스 내 모든 Yahoo 클라이언트는 총 최대 30시도와 시작 간 최소 1초를 공유한다. 기본 간격은 1.1초다. 여러 독립 프로세스 간 한도는 공유하지 않으므로 외부 실행기는 단일 프로세스로 직렬 실행해야 한다.

429·5xx·전송 오류·타임아웃만 재시도한다. `Retry-After` 초/HTTP 날짜를 읽으며 허용 대기보다 길면 조기 재시도하지 않고 돌려준다. 404·3xx·빈 응답은 즉시 오류다. 리다이렉트를 추적하지 않아 우회 요청을 숨기지 않는다. 정상 HTTP 본문이 잘못된 JSON이면 `parse_chart`에서 오류이며 자동 재조회하지 않는다. 오류는 `code`, `message`, `status`, `retry_after_seconds` 전체 구조다. 원본 `ValueError`의 고정 품질 오류 메시지는 바꾸지 않는다.

## 재현

프로젝트 루트에서:

```sh
CARGO_TARGET_DIR="$PWD/rust/yahoo-fetch/target" cargo test --manifest-path rust/yahoo-fetch/Cargo.toml
CARGO_TARGET_DIR="$PWD/rust/yahoo-fetch/target" cargo clippy --manifest-path rust/yahoo-fetch/Cargo.toml --all-targets -- -D warnings
.venv/bin/python -B rust/yahoo-fetch/verification/verify.py
.venv/bin/python -B rust/yahoo-fetch/verification/http_failures.py
.venv/bin/python -B rust/yahoo-fetch/verification/audit.py
```

검증 명령은 저장 원문만 사용하며 Yahoo를 재호출하지 않는다. 실제 수집 도구는 기존 호출 기록이 있으면 실행을 거부한다. 이를 삭제해서 재실행하지 말 것. `yahoo-fetch` 실행 파일은 한 줄 JSON 요청을 받아 한 줄 JSON으로 반환하는 검증용 명령 경계도 제공한다. `op`는 `spec`, `parse`, `aggregate`, `quality`, `judgment`, `frame`, `build`, `context`, `status`, `fetch`다.

## 안전과 미검증

사용자 설정·키·계좌·실제 DB와 홈 자료는 읽거나 쓰지 않았다. 토스는 `enabled=False` 모의 모듈만 사용했으며 실제 토스 API는 호출하지 않았다. 원본 Python의 설정 초기화를 피하려고 `serve_dashboard` 함수 세 개는 AST로 해당 함수만 읽어 실행했다. 원본 네트워크는 검증 중 소켓 차단으로 금지했다.

자세한 실제 요청·대조 결과·남은 제한은 이 폴더의 `VERIFICATION.md`를 참조한다. `rust-anything gate`는 메타파일 부재로 종료 2이며 통과가 아니다. 이 자료는 제품 전환·설치·배포 완료 주장이 아니다.
