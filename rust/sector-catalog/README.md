# chart-sector-catalog

`scripts/sector_catalog.py` 전체를 옮긴 순수 Rust 라이브러리다. 미국 섹터·업종
탐색 카탈로그 v2의 검증·조회만 담당하며 가격·차트·엔진·파일 쓰기·HTTP를
다루지 않는다. 별도 Cargo 작업공간이며 상위 `rust/Cargo.toml`을 고치지 않는다.

## 공개 API

- `load(Option<&Path>) -> Result<Arc<Catalog>, CatalogError>`
- `load_default()`, `load_path(path)`, `clear_cache()`, `default_catalog_path()`
- `watch_symbols(Option<&Catalog>) -> Result<Vec<String>, CatalogError>`
- `v1_sectors(Option<&Catalog>) -> Result<Vec<V1Sector>, CatalogError>`
- `v1_sectors_json(&[V1Sector]) -> String`
- `catalog_payload(Option<&Catalog>) -> Result<CatalogPayload, CatalogError>`
- `Catalog`의 `node`, `sector_nodes`, `industry_nodes`, `children`, `members`,
  `member_symbols`, `member_count`, `assets`, `groups`, `etf_nodes`
- `Node`, `Membership`, `Asset`, `Group`, `NodeKind`, `CatalogError`
- 원본 상수: `SCHEMA_VERSION`, `BENCHMARK`, `MAX_*`, `SECTORS`, `SECTOR_IDS`

`load(None)`은 `default_catalog_path()`가 가리키는 고정 프로젝트 카탈로그만
읽는다. 개인 홈·설정·외부 저장소·네트워크·설치 경로를 탐색하지 않는다.
`load`는 매번 원본 바이트의 SHA-256을 계산해 캐시 키로 쓰고, `Catalog.digest`는
원본과 같은 canonical JSON의 SHA-256이다.

## 원본 대조

`tests/fixtures/original-contract.json`과 `original-cases.json`은 서로 다른
두 프로세스에서 `scripts/sector_catalog.py`를 실행해 기록했고, 두 출력은
바이트가 같았다. 기록에는 원본 모듈·소비 모듈·카탈로그의 SHA-256이 들어 있다.

- 실제 공개 카탈로그: 16개 노드·6개 멤버십 전체 필드, 광역 11개 순서,
  업종/ETF/멤버 목록, 자산/그룹, `watch_symbols`, v1 목록 본문,
  `catalog_payload` 본문, canonical JSON과 SHA-256을 531개 값으로 대조한다.
- 합성·실제 변형: 정상 경계와 오류 246건(합성 191, 실제 카탈로그 변형 18,
  원시 JSON 26, 생성 상한 11)을 원본이 기록한 이유/개정과 대조한다. 원본의
  오류 이유 60개를 모두 시험한다.
- Rust 시험 25개(단위 22, 외부 공개 API 3)가 위 대조와 파일 경계를 실행한다.
- 파일 동작: 없는 파일, 폴더, 256 KiB 경계, 잘못된 UTF-8, 같은 크기·같은
  mtime 교체, 같은 내용 재사용을 시험한다.

## 명령

```sh
cd rust/sector-catalog
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo fmt -- --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --offline --all-targets -- -D warnings
```

`rust-anything gate`는 이 저장소에 `rust-anything.json`이 없어 실행되지 않는다
(종료 코드 2). `bridge`로 생성한 단위가 아니라 원본 모듈 전체를 직접 옮겼기
때문이며, `fmt`·`clippy`·시험은 위 명령으로 직접 확인한다.

## 남은 경계

- CPython은 외톨이 서로게이트 이스케이프를 문자열로 받아들이지만 UTF-8
  인코딩 단계에서 실패한다. 이 라이브러리는 그런 입력을 `invalid-json`으로
  거절한다. 정상 카탈로그와 개정 해시에는 영향이 없다.
- JSON 중첩 깊이는 512로 제한한다. CPython 기본 재귀 한도보다 낮지만 검증된
  카탈로그는 훨씬 얕다.
- URL 호스트의 NFKC 검사는 `/ ? # @ :`를 새로 만드는 호환 문자 19개만
  확인한다. 원본 `_checknetloc`가 거절하는 다른 정규화 차이는 남아 있다.
- `catalog_payload`는 탐색 목록 응답 중 카탈로그에서 결정되는 부분만 만든다.
  저장 자료·엔진·시각·HTTP 상태는 이 크레이트의 범위가 아니다.
