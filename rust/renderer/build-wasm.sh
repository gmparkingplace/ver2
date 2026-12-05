#!/usr/bin/env bash
# 차트 렌더러 WebAssembly 빌드.
#
# 고정하는 것:
# - Rust target: wasm32-unknown-unknown
# - wasm-bindgen CLI: 0.2.130 (crate `wasm-bindgen = "=0.2.130"`와 같은 버전)
# - Cargo.lock: `--locked`로 고정
# - 빌드 캐시: CARGO_TARGET_DIR(기본 /tmp/chart-wasm-target)
# - 출력: pkg/renderer.js, pkg/renderer_bg.wasm (`--target web`, `--no-typescript`)
#
# 옵션:
#   --check-repro  Rust 재컴파일과 wasm-bindgen 재생성의 해시가 같은지 확인한다.
#   --single-file  빌드 뒤 단일 파일 오프라인 페이지(web/offline.html)를 생성한다.
#                  로더·글루·wasm·내장 자료 조립은 verification/build-offline.py가 한다.
#   두 옵션을 함께 쓸 수 있다.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUST_TARGET="wasm32-unknown-unknown"
WASM_BINDGEN_VERSION="0.2.130"
WASM_BINDGEN_BIN="${WASM_BINDGEN_BIN:-~/.cargo/bin/wasm-bindgen}"
TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/chart-wasm-target}"
OUT_DIR="$ROOT/web/pkg"
OUT_NAME="renderer"
CHECK_REPRO="false"
SINGLE_FILE="false"
for argument in "$@"; do
  case "$argument" in
    --check-repro) CHECK_REPRO="true" ;;
    --single-file) SINGLE_FILE="true" ;;
    *)
      echo "빌드 실패: 알 수 없는 인자: $argument" >&2
      exit 1
      ;;
  esac
done

fail() {
  echo "빌드 실패: $*" >&2
  exit 1
}

[ -x "$WASM_BINDGEN_BIN" ] || fail "wasm-bindgen 실행 파일이 없습니다: $WASM_BINDGEN_BIN"
ACTUAL_VERSION="$("$WASM_BINDGEN_BIN" --version | awk '{print $2}')"
[ "$ACTUAL_VERSION" = "$WASM_BINDGEN_VERSION" ] \
  || fail "wasm-bindgen 버전 불일치: 기대 $WASM_BINDGEN_VERSION, 실제 $ACTUAL_VERSION"
rustup target list --installed 2>/dev/null | grep -qx "$RUST_TARGET" \
  || fail "Rust target이 설치되어 있지 않습니다: $RUST_TARGET"
[ -f "$ROOT/Cargo.lock" ] || fail "Cargo.lock이 없습니다(재현 빌드에 필요)."

export CARGO_TARGET_DIR="$TARGET_DIR"
WASM_PATH="$TARGET_DIR/$RUST_TARGET/release/chart_renderer.wasm"

echo "cargo: $(cargo --version)"
echo "rustc: $(rustc --version)"
echo "wasm-bindgen: $ACTUAL_VERSION"
echo "target: $RUST_TARGET"
echo "CARGO_TARGET_DIR: $TARGET_DIR"

(cd "$ROOT" && cargo build --release --locked --target "$RUST_TARGET" --features wasm)
[ -f "$WASM_PATH" ] || fail "빌드 산출물이 없습니다: $WASM_PATH"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
"$WASM_BINDGEN_BIN" --target web --out-dir "$OUT_DIR" --out-name "$OUT_NAME" \
  --no-typescript "$WASM_PATH"

WASM_SHA="$(sha256sum "$OUT_DIR/renderer_bg.wasm" | cut -d' ' -f1)"
JS_SHA="$(sha256sum "$OUT_DIR/renderer.js" | cut -d' ' -f1)"

if [ "$CHECK_REPRO" = "true" ]; then
  echo "재현성 확인: Rust 재컴파일 + wasm-bindgen 재생성"
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/chart-renderer-repro.XXXXXX")"
  trap 'rm -rf "$TMP_DIR"' EXIT
  touch "$ROOT/src/lib.rs"
  (cd "$ROOT" && cargo build --release --locked --target "$RUST_TARGET" --features wasm)
  "$WASM_BINDGEN_BIN" --target web --out-dir "$TMP_DIR" --out-name "$OUT_NAME" \
    --no-typescript "$WASM_PATH"
  REPRO_WASM_SHA="$(sha256sum "$TMP_DIR/renderer_bg.wasm" | cut -d' ' -f1)"
  REPRO_JS_SHA="$(sha256sum "$TMP_DIR/renderer.js" | cut -d' ' -f1)"
  [ "$WASM_SHA" = "$REPRO_WASM_SHA" ] || fail "wasm 해시가 재빌드에서 달라졌습니다"
  [ "$JS_SHA" = "$REPRO_JS_SHA" ] || fail "글루 해시가 재빌드에서 달라졌습니다"
  echo "재현성 확인 통과: wasm $WASM_SHA, js $JS_SHA"
fi

cat > "$OUT_DIR/build-info.json" <<JSON
{
  "schema": "chart-renderer/wasm-build@1",
  "crate": "chart-renderer",
  "target": "$RUST_TARGET",
  "wasmBindgen": "$ACTUAL_VERSION",
  "cargo": "$(cargo --version | cut -d' ' -f2)",
  "rustc": "$(rustc --version | cut -d' ' -f2)",
  "glueEntry": "pkg/renderer.js",
  "wasm": { "path": "pkg/renderer_bg.wasm", "sha256": "$WASM_SHA", "bytes": $(stat -c%s "$OUT_DIR/renderer_bg.wasm") },
  "glue": { "path": "pkg/renderer.js", "sha256": "$JS_SHA", "bytes": $(stat -c%s "$OUT_DIR/renderer.js") }
}
JSON

echo "wasm sha256: $WASM_SHA ($(stat -c%s "$OUT_DIR/renderer_bg.wasm") bytes)"
echo "glue sha256: $JS_SHA ($(stat -c%s "$OUT_DIR/renderer.js") bytes)"
echo "출력: $OUT_DIR"

if [ "$SINGLE_FILE" = "true" ]; then
  echo "== 단일 파일 오프라인 페이지 생성 =="
  BUILTIN="$ROOT/verification/builtin-data.json"
  DATA_JS="${CHART_RENDERER_DATA_JS:-$(cd "$ROOT/../.." && pwd)/results/dashboard/data.js}"
  NATIVE_TARGET_DIR="${CHART_RENDERER_NATIVE_TARGET_DIR:-/tmp/chart-rust-whole-scope-x8pnmmua/target}"
  if [ ! -f "$BUILTIN" ]; then
    echo "내장 자료 생성: $DATA_JS"
    CARGO_TARGET_DIR="$NATIVE_TARGET_DIR" cargo run --quiet --locked \
      --manifest-path "$ROOT/Cargo.toml" --example gen_builtin_data -- \
      "$DATA_JS" "$BUILTIN" 160
  fi
  python3 "$ROOT/verification/build-offline.py" --data-js "$DATA_JS"
fi
