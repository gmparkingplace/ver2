# 저점 R/H 이식

`chart-low-entry`는 저점 기초 시계열·규칙·진입 판정·캐시·화면 맥락·독립 명령 계산을 Rust로 실행합니다. 상위 실행기에 연결하기 위한 공개 인터페이스는 [API.md](API.md)에 있습니다. 제품 코드에는 원본 실행·Python·Node 호출이 없습니다.

## 구현 범위

- 확정 전 우측 봉의 피벗 제외, 동일 저고점의 마지막 극값 선택, 원래 순서의 저점/고점, Wilder ATR14의 반복 연산 순서 및 준비 구간.
- D/W/M 날짜 검증과 H4 숫자 시각, 주식 H4 세션 연속성, 가격/거래량 누락의 차이, 구간 단절과 ATR 재준비, 미래 봉을 읽지 않는 접두 분석.
- R의 이탈→회복→재시험→돌파와 H의 높은 저점→돌파, 기한·고정 무효선·추격 상한·신호 검토 기간·새 구조 대체, 모든 사건과 원래 식별자.
- 보조 근거 11개, 원본 한국어 설명과 무효 근거, 독립 OR와 같은 시각 H 우선, 순서·중복·역사 모드·시각 차단·잠정봉.
- 원천/접두 LRU와 가격·거래량 정정, 과거 봉 삭제 및 새 첫 봉, 정정으로 사라진 구조, 원천 개정, 통계.
- 전체 맥락 및 패널, 선택 구조/수동 과거 구조, 표식/기하, 전략군/차트 어댑터의 검색 식별자와 설정 식별자.
- `chartctl low` 배열 어댑터와 읽기 전용 SQLite 선택. CLI와 같은 D/H4 선택 및 R/H/both, 0.25/0.5/1 ATR, 정확한 시점 오류.

## 실행

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/low-entry/Cargo.toml
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/low-entry/Cargo.toml --all-targets -- -D warnings
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo build --offline --manifest-path rust/low-entry/Cargo.toml
```

독립 실행기는 JSONL을 받습니다. 예를 들어 `{"op":"low","frames":프레임,"options":{"symbol":"TEST","tf":"D","asOf":"2026-01-27","strategy":"both","maxAtr":0.5,"now":1769526000000}}`를 표준입력으로 전달합니다. `foundation`, `analyze`, `evaluate`, `context`, `entryContext`, `chartDecision`, `panel`, `cache`, `stats`, `view`, `readCache`도 제공합니다. 제품의 기존 명령행 해석·종료코드 연결은 상위 실행기 담당입니다.

## 검산

[검산 보고](verification/REPORT.md), [전체 비교](verification/comparison.json), [원래 명령 비교](verification/cli-report.json)를 참고합니다. 원본 기록 두 개는 네이티브 시험에 고정 포함되어 `cargo test --offline`만으로 깊은 비교를 재현합니다. 검산 도구만 Python/Node를 사용합니다.

## 한계

- 상위 앱/브라우저/배포 통합과 운영 공급처/실제 서버는 이 단위의 시험 대상이 아닙니다. 화면 DOM이나 SVG 그리기 자체가 아니라 판단 객체와 그림용 자료를 이식했습니다.
- 시각 판정은 공개된 `chart-entry-core::timing::assess`를 재사용합니다. 그 모듈의 ISO 시각 입력·현대 미국 DST 범위를 따릅니다. 2021년 이전 미국 실시간 체결 동기화와 비표준 Date.parse 문자열은 검증하지 않았습니다.
- 숫자 표식의 원본은 호스트 지역 시각을 사용합니다. 현재 검산은 `TZ=Asia/Seoul`로 고정하며 Rust 표식도 이 지역 시각을 사용합니다. 다른 지역 시각의 표식 표시 동등성은 미검증입니다.
- JSON 밖의 `undefined`, `NaN`, `Infinity`, `bigint`, 객체 속성 접근자, 순환 객체, 동결 객체 참조 동일성은 JSON/Rust 소유권 경계에 전달되지 않습니다. JSON의 필드 누락과 null 및 0은 구분합니다.
- 감사 보고 전용 `audit`, `pathStats`는 `chartctl low` 사용자 명령이 아니며 이 공개 API에 포함하지 않았습니다.
- SQLite 오류의 운영체제 문구는 원본 Python traceback과 바이트 일치를 주장하지 않습니다. 실패를 반환하며 새 DB를 만들거나 다른 원천으로 대체하지 않습니다.
