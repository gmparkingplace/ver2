# 매물대(volume profile) Rust 이식

`volume-profile.js`의 `VolumeProfile.build(candles, index)`와 `chartctl.py` `run_vp`의
조회 후 index→payload 계산 계약을 옮긴 순수 Rust 라이브러리다. 네트워크·파일 탐색·
Node/Python/JS subprocess·원본 소스 읽기는 제품 경로에 없다. 원본 JS는
`oracle/`의 개발 전용 시험 오라클에서만 호출한다.

## 크레이트

| 항목 | 값 |
|---|---|
| 경로 | `rust/volume-profile` |
| Cargo 패키지 | `chart-volume-profile` |
| 라이브러리 | `chart_volume_profile` |
| 버전 | `0.1.0` |

[상위 작업공간](../Cargo.toml)에 등록했으며 [독립 명령](../chartctl/src/lib.rs) `chartctl vp`가 직접 호출한다. 프로젝트 루트에서는 `cargo test --offline --manifest-path rust/Cargo.toml -p chart-volume-profile`로 시험한다.

## 공개 API

| API | 계약 |
|---|---|
| `build(candles: &[Value], index: f64) -> Result<Option<VolumeProfile>, Error>` | JS `build(candles, index)`의 순수 이식. `index`는 JS 숫자와 같은 의미다. |
| `build_at(candles: &[Value], index: usize) -> Result<Option<VolumeProfile>, Error>` | 정수 인덱스 편의 함수. `build(candles, index as f64)`와 같다. |
| `payload(lookup: &Value, code: &str, as_of: Option<&str>, js_origin: Option<&str>) -> Result<Payload, Error>` | `chartctl.py` `run_vp`의 index 선택·오류 문구·봉투를 옮긴다. `js_origin`은 호출자가 명시한 값만 쓰고 `None`이면 `null`이다. |
| `VolumeProfile::to_json_value()` / `to_js_json()` | JSON 값 / JS `JSON.stringify`와 같은 수 표기의 문자열 |
| `Payload::to_json_value()` / `to_js_json()` | 전자는 원본 `asOf` 값을 보존한다. 후자는 전체를 JS 숫자로 변환하므로 Python 바깥 봉투와 일치해야 하는 명령 출력에는 쓰지 않는다. |
| `value_to_js_json(&Value) -> String` | 임의 JSON 값의 JS 수 표기 직렬화 |
| `VERSION`, `METHOD`, `BIN_COUNT`, `MIN_VALID_CANDLES` | `vp-1`, `hlc3`, `12`, `10` |

`VolumeProfile`/`Bin`/`Payload`는 `Serialize`를 구현한다. `Serialize`는
`to_json_value()`를 쓰므로 비유한 수를 `null`로 바꾸고 `from`/`to` 누락을 보존한다.
다만 `serde_json::to_string`의 기본 수 표기는 JS와 같지 않을 수 있으므로, JS 텍스트가
계약인 곳은 `to_js_json()`을 쓴다. `chartctl.py` CLI는 그 값을 다시 Python
`json.dumps`로 출력하므로 CLI 바깥 봉투의 바이트 표기는 이 라이브러리의 계약이 아니다.

## 계약 요약

- `candles.slice(0, index + 1)`을 JS `slice`의 `ToIntegerOrInfinity` 의미로 자른다.
  음수·소수·`NaN`·`±Infinity` 인덱스도 원본과 같다.
- 유효 봉: `low`, `high`, `close`, `volume`이 모두 `Number.isFinite`이고
  `low > 0`, `high >= low`, `low <= close <= high`, `volume >= 0`.
  `open`, `time`은 유효성 판정에 쓰지 않는다.
- 유효 봉 10개 미만이면 `None`(= JSON `null`).
- 가격 폭이 0이면 1구간, 아니면 12구간. 각 봉은 HLC3를 `low + i*step` 경계의
  구간에 넣고, 구간 순서대로 거래량을 더한다. `share`, `peak`도 원문 순서·동점 규칙.
- `from`/`to`는 유효 봉의 첫/마지막 `time`이다. 키가 없으면 JSON에서 생략,
  `null`이면 `null`이다. Node `JSON.parse`처럼 수는 f64로 정규화한다.
- `payload`의 `asOf`는 Python 쪽 원본 값이라 2^53 초과 정수를 그대로 보존한다.
  반면 `volumeProfile.from/to`는 Node 쪽 값이라 f64로 반올림된다. 원본의 두 계층을
  그대로 옮긴 것이다.
- `jsOrigin`은 `Some("repo-tree")`처럼 호출자가 넘긴 문자열만 쓰거나, `None`이면
  `null`이다. 라이브러리가 `"repo-tree"`, `"server:..."`, `"rust"` 같은 값을 만들지 않는다.

## 빠른 사용

```rust
use chart_volume_profile::{build, payload};
use serde_json::Value;

fn example(candles: &[Value], index: usize) -> Result<(), String> {
    let profile = build(candles, index as f64).map_err(|e| e.to_string())?;
    let text = match profile {
        Some(profile) => profile.to_js_json(),
        None => "null".to_owned(),
    };
    println!("{text}");
    Ok(())
}

fn envelope(lookup: &Value) -> Result<String, String> {
    // origin은 호출자가 실제 출처를 확인해 넘긴다. 여기서 추론하지 않는다.
    let result = payload(lookup, "CODE", None, Some("caller:verified-origin"))
        .map_err(|e| e.to_string())?;
    Ok(result.to_js_json())
}
```

## 검증

합성 사례는 build 63개, payload 34개다. 원본 UMD `build`와 실제 `chartctl.run_vp`를
개발 전용 오라클로 호출해 만들었고, Rust는 부동소수 허용오차 0으로 모든 필드를
비교한다. 자세한 명령·결과·한계는 [verification/VERIFICATION.md](verification/VERIFICATION.md),
기계 판독용 기록은 [verification/manifest.json](verification/manifest.json)에 있다.

```sh
cargo test --offline --locked --manifest-path rust/Cargo.toml -p chart-volume-profile
cargo test --offline --locked --manifest-path rust/Cargo.toml \
  -p chart-volume-profile -p chart-js-json -p chart-json-compat -p chartctl
```

두 번째 명령은 `serde_json/arbitrary_precision`이 함께 켜졌을 때도 JS 표기를 대조한다. [공용 직렬화기](../js-json/src/lib.rs)는 이 기능과 무관하게 JS 숫자와 인덱스 키 순서를 명시적으로 처리한다.

## 경계와 한계

- `record`/`build`/`diff`/`bench`/`shadow`/`gate`는 이 수작성 순수 라이브러리에
  `rust-anything.json`(bridge 산출물)이 없어 실행되지 않는다. 시도 결과는
  `verification/manifest.json`에 종료코드·메시지까지 기록했다. gate 통과를 주장하지 않는다.
- `null` 봉은 원본 JS `TypeError` 자리에서 `Error::NullBar`, 비객체 봉은 Python
  `AttributeError` 자리에서 `Error::BarNotObject`가 된다. 실패 사실은 옮겼지만 엔진별
  메시지 바이트는 재현하지 않는다.
- 비유한 수 입력(`NaN`/`Infinity`)은 `serde_json::Value`로 표현할 수 없다. 제품의
  `/api/lookup` JSON은 유한 수이고, 원본 JS도 그런 입력은 필터에서 버린다.
- `Math.min(...cs.map(...))`의 엔진 호출 스택 한계(수십만 봉)는 모델링하지 않는다.
  실제 차트 자료 범위의 동작은 같다.
- `payload`는 조회 성공 이후 계약만 다룬다. HTTP 오류, `{"error": ...}` 봉투,
  `_resolve_vp_js`의 파일/서버 탐색은 호출자 몫이다.
- 외부 경로는 코드에 하드코딩하지 않는다. 오라클 스크립트는 `--module`,
  `--chartctl`, `--out` 인자만 받는다.
