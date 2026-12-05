# market-response — `_with_meta` 요청 조립

`scripts/serve_dashboard.py`의 작업본 294~312행에 있는 `_with_meta(payload, cache)`를
Rust로 옮긴 라이브러리다. 기존 Rust 앱의 요청 경로에 아직 연결하지 않았고, 이 crate
안에서 조립과 실제 의존성 호출을 검증했다.

원본은 함수 하나지만 성격이 둘로 나뉜다.

* **조립** — 시간대 결정, 세션 1회 선택, `cache` 얕은 병합, `dailyBasisMeta` 조건,
  주·월봉 재사용과 삽입 순서. 이 crate가 소유한다.
* **단위 계산** — 시장 분류·달력 세션·판정 메타·일봉 기준. 이미 이식된
  `chart-market-calendar`(경로 의존성)와 `chart-frame-meta`(task59 라이브러리, 경로
  의존성)를 **그대로 호출**한다. 다시 구현하거나 가짜 값을 넣지 않는다.

## 파일

| 파일 | 내용 |
|---|---|
| `src/lib.rs` | `with_meta`, `with_meta_with`, `Deps`, `Live`, `Error` |
| `tests/oracle.rs` | 동결 기록 대조 6개 시험(조립 재생·실제 의존성·직접 연결·세션 1회·Toss 미설정·id) |
| `oracle/record.py` | 개발 전용 기록기. 원본 294~312행을 그대로 잘라 실행한다 |
| `oracle/expected.jsonl` | 동결 fixture 35건(성공 24, 실패 11) |
| `API.md` | 공개 서명, 의존성 대응, 검증 수치, 범위 밖 |
| `verification/` | 실행 환경·원본 2회 해시·cargo fmt/clippy/test 로그 |

## 계약

1. `payload.symbol`로 시간대를 정한다. 문자열이 아니면 원본과 같은
   `AttributeError` 문구로 실패한다.
2. 세션은 `payload.source`로 **항상 정확히 한 번** 고른다. `cache`의 `source`는
   병합 뒤 판정 계층에서만 보인다.
3. `cache`는 `{**payload, **cache}`이며 기존 키는 자리를 지키고 새 키만 뒤에 붙는다.
4. `tf`는 키가 없을 때만 `"D"`다. `null`은 그대로 판정 계층에 전달된다.
5. `dailyBasisMeta`는 병합 결과가 아니라 `payload`에서 읽는다. `null`·없음 +
   `source == "toss"` + `tf == "D"`일 때만 계산하고, `false`·`{}`·객체는 그대로
   보존한다.
6. `weekly`/`monthly`는 `payload`의 **키 존재**로 판단하고 루트 세션 하나를
   재사용하며, 이미 있던 위치에서 갱신된다.

## 재현

```sh
cd rust/market-response

# 1) 원본 기록 두 번 — 고정 시계·빈 합성 HOME·최소 PATH
env -i HOME=/tmp/mr-empty-home PATH=/usr/bin:/bin TZ=UTC \
  ../../.venv/bin/python -I -B oracle/record.py --out /tmp/mr-a.jsonl
env -i HOME=/tmp/mr-empty-home PATH=/usr/bin:/bin TZ=UTC \
  ../../.venv/bin/python -I -B oracle/record.py --out /tmp/mr-b.jsonl
sha256sum /tmp/mr-a.jsonl /tmp/mr-b.jsonl oracle/expected.jsonl

# 2) 서식·정적 검사·시험 (루트 Cargo.lock을 쓰지 않는다)
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo fmt --check
cargo clippy --offline --locked --all-targets -- -D warnings
cargo test --offline --locked
```

`cargo fmt`는 `--offline`/`--locked`를 받지 않는 서식 명령이라 대상 디렉터리만 맞춘다.
나머지는 요구된 플래그 그대로다.

## 검증 결과

* 원본 기록 2회 SHA-256 동일: `ebc2216575756f5311911024ff36d6ab5ee85e79971bec519a84a86386585ff6`
* fixture 35건(성공 24·실패 11)에서 값·키 순서·바이트·예외 문구 차이 **0**
* 실제 달력·판정·기준 함수를 호출한 `with_meta`도 35건 전부 같은 바이트
* 시험 6개 통과, clippy 경고 0, fmt 차이 0
* 빈 환경(`env -i`)에서 시험 바이너리 직접 실행 6개 통과

자세한 수치와 한계는 [API.md](API.md), [검증 기록](verification/README.md)에 있다.
