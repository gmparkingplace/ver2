#!/usr/bin/env bash
# 차트 보조기 화면(ui) WebAssembly 빌드.
#
# 고정하는 것:
# - Rust target: wasm32-unknown-unknown
# - wasm-bindgen CLI: 0.2.130 (crate `wasm-bindgen = "=0.2.130"`와 같은 버전)
# - Cargo.lock: `--locked`
# - 빌드 캐시: CARGO_TARGET_DIR(기본 /tmp/chart-ui-target)
# - 출력: web/pkg/ui.js, web/pkg/ui_bg.wasm (`--target web`, `--no-typescript`)
#
# 옵션:
#   --check-repro   Rust 재컴파일과 wasm-bindgen 재생성 해시가 같은지 확인한다.
#   --check-fixture 공개 내장 자료(data.js)에서 고정 자료·기대 패널을 다시 만들어
#                   현재 파일과 바이트가 같은지 확인한다(다르면 원래 파일을 복원).
#   --regen-fixture 고정 자료·기대 패널을 data.js에서 다시 만든다(의도적 갱신).
#   기본 실행은 고정 자료가 없을 때만 한 번 생성한다.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUST_TARGET="wasm32-unknown-unknown"
WASM_BINDGEN_VERSION="0.2.130"
WASM_BINDGEN_BIN="${WASM_BINDGEN_BIN:-~/.cargo/bin/wasm-bindgen}"
TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/chart-ui-target}"
NATIVE_TARGET_DIR="${CHART_UI_NATIVE_TARGET_DIR:-/tmp/chart-ui-native-target}"
OUT_DIR="$ROOT/web/pkg"
OUT_NAME="ui"
FIXTURE="$ROOT/verification/fixture-data.json"
EXPECTED="$ROOT/verification/expected-panels.json"
VERDICT_CASES="$ROOT/verification/verdict-cases.json"
STAGE3_FIXTURES="$ROOT/verification/stage3-fixtures.json"
EXPECTED_STAGE3="$ROOT/verification/expected-stage3.json"
EXPECTED_STAGE4="$ROOT/verification/expected-stage4.json"
EXPECTED_SECTOR="$ROOT/verification/expected-sector.json"
EXPECTED_SCREENER="$ROOT/verification/expected-screener-model.json"
EXPECTED_SCREENER_PANEL="$ROOT/verification/expected-screener-panel.json"
EXPECTED_RESEARCH="$ROOT/verification/expected-research.json"
EXPECTED_PREPARE="$ROOT/verification/expected-screener-prepare.json"
EXPECTED_REVIEW="$ROOT/verification/expected-screener-review.json"
EXPECTED_RESEARCH_MORE="$ROOT/verification/expected-research-more.json"
EXPECTED_RESEARCH_SCENARIOS="$ROOT/verification/expected-research-scenarios.json"
EXPECTED_CHART_LEGEND="$ROOT/verification/expected-chart-legend.json"
DATA_JS="${CHART_UI_DATA_JS:-$ROOT/../../results/dashboard/data.js}"
CHECK_REPRO="false"
CHECK_FIXTURE="false"
REGEN_FIXTURE="false"
for argument in "$@"; do
  case "$argument" in
    --check-repro) CHECK_REPRO="true" ;;
    --check-fixture) CHECK_FIXTURE="true" ;;
    --regen-fixture) REGEN_FIXTURE="true" ;;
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

generate_fixture() {
  [ -f "$DATA_JS" ] || fail "고정 자료 생성에 필요한 data.js가 없습니다: $DATA_JS (CHART_UI_DATA_JS로 지정)"
  echo "고정 자료 생성: $DATA_JS"
  ( cd "$ROOT" && CARGO_TARGET_DIR="$NATIVE_TARGET_DIR" cargo run --quiet --locked \
      --example gen_fixtures -- "$DATA_JS" 160 )
}

if [ "$REGEN_FIXTURE" = "true" ]; then
  generate_fixture
elif [ "$CHECK_FIXTURE" = "true" ]; then
  BACKUP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/chart-ui-fixture.XXXXXX")"
  trap 'rm -rf "$BACKUP_DIR"' EXIT
  cp "$FIXTURE" "$BACKUP_DIR/fixture-data.json"
  cp "$EXPECTED" "$BACKUP_DIR/expected-panels.json"
  cp "$VERDICT_CASES" "$BACKUP_DIR/verdict-cases.json"
  cp "$EXPECTED_STAGE3" "$BACKUP_DIR/expected-stage3.json"
  cp "$EXPECTED_STAGE4" "$BACKUP_DIR/expected-stage4.json"
  cp "$EXPECTED_SECTOR" "$BACKUP_DIR/expected-sector.json"
  cp "$EXPECTED_SCREENER" "$BACKUP_DIR/expected-screener-model.json"
  cp "$EXPECTED_SCREENER_PANEL" "$BACKUP_DIR/expected-screener-panel.json"
  cp "$EXPECTED_RESEARCH" "$BACKUP_DIR/expected-research.json"
  cp "$EXPECTED_PREPARE" "$BACKUP_DIR/expected-screener-prepare.json"
  cp "$EXPECTED_REVIEW" "$BACKUP_DIR/expected-screener-review.json"
  cp "$EXPECTED_RESEARCH_MORE" "$BACKUP_DIR/expected-research-more.json"
  cp "$EXPECTED_RESEARCH_SCENARIOS" "$BACKUP_DIR/expected-research-scenarios.json"
  cp "$EXPECTED_CHART_LEGEND" "$BACKUP_DIR/expected-chart-legend.json"
  generate_fixture
  if ! cmp -s "$FIXTURE" "$BACKUP_DIR/fixture-data.json" \
     || ! cmp -s "$EXPECTED" "$BACKUP_DIR/expected-panels.json" \
     || ! cmp -s "$VERDICT_CASES" "$BACKUP_DIR/verdict-cases.json" \
     || ! cmp -s "$EXPECTED_STAGE3" "$BACKUP_DIR/expected-stage3.json" \
     || ! cmp -s "$EXPECTED_STAGE4" "$BACKUP_DIR/expected-stage4.json" \
     || ! cmp -s "$EXPECTED_SECTOR" "$BACKUP_DIR/expected-sector.json" \
     || ! cmp -s "$EXPECTED_SCREENER" "$BACKUP_DIR/expected-screener-model.json" \
     || ! cmp -s "$EXPECTED_SCREENER_PANEL" "$BACKUP_DIR/expected-screener-panel.json" \
     || ! cmp -s "$EXPECTED_RESEARCH" "$BACKUP_DIR/expected-research.json" \
     || ! cmp -s "$EXPECTED_PREPARE" "$BACKUP_DIR/expected-screener-prepare.json" \
     || ! cmp -s "$EXPECTED_REVIEW" "$BACKUP_DIR/expected-screener-review.json" \
     || ! cmp -s "$EXPECTED_RESEARCH_MORE" "$BACKUP_DIR/expected-research-more.json" \
     || ! cmp -s "$EXPECTED_RESEARCH_SCENARIOS" "$BACKUP_DIR/expected-research-scenarios.json" \
     || ! cmp -s "$EXPECTED_CHART_LEGEND" "$BACKUP_DIR/expected-chart-legend.json"; then
    cp "$BACKUP_DIR/fixture-data.json" "$FIXTURE"
    cp "$BACKUP_DIR/expected-panels.json" "$EXPECTED"
    cp "$BACKUP_DIR/verdict-cases.json" "$VERDICT_CASES"
    cp "$BACKUP_DIR/expected-stage3.json" "$EXPECTED_STAGE3"
    cp "$BACKUP_DIR/expected-stage4.json" "$EXPECTED_STAGE4"
    cp "$BACKUP_DIR/expected-sector.json" "$EXPECTED_SECTOR"
    cp "$BACKUP_DIR/expected-screener-model.json" "$EXPECTED_SCREENER"
    cp "$BACKUP_DIR/expected-screener-panel.json" "$EXPECTED_SCREENER_PANEL"
    cp "$BACKUP_DIR/expected-research.json" "$EXPECTED_RESEARCH"
    cp "$BACKUP_DIR/expected-screener-prepare.json" "$EXPECTED_PREPARE"
    cp "$BACKUP_DIR/expected-screener-review.json" "$EXPECTED_REVIEW"
    cp "$BACKUP_DIR/expected-research-more.json" "$EXPECTED_RESEARCH_MORE"
    cp "$BACKUP_DIR/expected-research-scenarios.json" "$EXPECTED_RESEARCH_SCENARIOS"
    cp "$BACKUP_DIR/expected-chart-legend.json" "$EXPECTED_CHART_LEGEND"
    fail "고정 자료 재생성 결과가 기존 파일과 다릅니다."
  fi
  echo "고정 자료 재현 확인 통과: $(sha256sum "$FIXTURE" | cut -d' ' -f1)"
elif [ ! -f "$FIXTURE" ] || [ ! -f "$EXPECTED" ] || [ ! -f "$VERDICT_CASES" ] || [ ! -f "$EXPECTED_STAGE3" ] || [ ! -f "$EXPECTED_STAGE4" ] || [ ! -f "$EXPECTED_SECTOR" ] || [ ! -f "$EXPECTED_SCREENER" ] || [ ! -f "$EXPECTED_SCREENER_PANEL" ] || [ ! -f "$EXPECTED_RESEARCH" ] || [ ! -f "$EXPECTED_PREPARE" ] || [ ! -f "$EXPECTED_REVIEW" ] || [ ! -f "$EXPECTED_RESEARCH_MORE" ] || [ ! -f "$EXPECTED_RESEARCH_SCENARIOS" ] || [ ! -f "$EXPECTED_CHART_LEGEND" ]; then
  generate_fixture
fi

export CARGO_TARGET_DIR="$TARGET_DIR"
WASM_PATH="$TARGET_DIR/$RUST_TARGET/release/chart_ui.wasm"

echo "cargo: $(cargo --version)"
echo "rustc: $(rustc --version)"
echo "wasm-bindgen: $ACTUAL_VERSION"
echo "target: $RUST_TARGET"
echo "CARGO_TARGET_DIR: $TARGET_DIR"

( cd "$ROOT" && cargo build --release --locked --target "$RUST_TARGET" --features wasm )
[ -f "$WASM_PATH" ] || fail "빌드 산출물이 없습니다: $WASM_PATH"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
"$WASM_BINDGEN_BIN" --target web --out-dir "$OUT_DIR" --out-name "$OUT_NAME" \
  --no-typescript "$WASM_PATH"

WASM_SHA="$(sha256sum "$OUT_DIR/ui_bg.wasm" | cut -d' ' -f1)"
JS_SHA="$(sha256sum "$OUT_DIR/ui.js" | cut -d' ' -f1)"
FIXTURE_SHA="$(sha256sum "$FIXTURE" | cut -d' ' -f1)"
EXPECTED_SHA="$(sha256sum "$EXPECTED" | cut -d' ' -f1)"
VERDICT_CASES_SHA="$(sha256sum "$VERDICT_CASES" | cut -d' ' -f1)"
STAGE3_FIXTURES_SHA="$(sha256sum "$STAGE3_FIXTURES" | cut -d' ' -f1)"
EXPECTED_STAGE3_SHA="$(sha256sum "$EXPECTED_STAGE3" | cut -d' ' -f1)"
EXPECTED_STAGE4_SHA="$(sha256sum "$EXPECTED_STAGE4" | cut -d' ' -f1)"
EXPECTED_SECTOR_SHA="$(sha256sum "$EXPECTED_SECTOR" | cut -d' ' -f1)"
EXPECTED_SCREENER_SHA="$(sha256sum "$EXPECTED_SCREENER" | cut -d' ' -f1)"
EXPECTED_SCREENER_PANEL_SHA="$(sha256sum "$EXPECTED_SCREENER_PANEL" | cut -d' ' -f1)"
EXPECTED_RESEARCH_SHA="$(sha256sum "$EXPECTED_RESEARCH" | cut -d' ' -f1)"
EXPECTED_PREPARE_SHA="$(sha256sum "$EXPECTED_PREPARE" | cut -d' ' -f1)"
EXPECTED_REVIEW_SHA="$(sha256sum "$EXPECTED_REVIEW" | cut -d' ' -f1)"
EXPECTED_RESEARCH_MORE_SHA="$(sha256sum "$EXPECTED_RESEARCH_MORE" | cut -d' ' -f1)"
EXPECTED_RESEARCH_SCENARIOS_SHA="$(sha256sum "$EXPECTED_RESEARCH_SCENARIOS" | cut -d' ' -f1)"
EXPECTED_CHART_LEGEND_SHA="$(sha256sum "$EXPECTED_CHART_LEGEND" | cut -d' ' -f1)"
PAGE_SHA="$(sha256sum "$ROOT/web/index.html" | cut -d' ' -f1)"

if [ "$CHECK_REPRO" = "true" ]; then
  echo "재현성 확인: Rust 재컴파일 + wasm-bindgen 재생성"
  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/chart-ui-repro.XXXXXX")"
  trap 'rm -rf "$TMP_DIR"' EXIT
  touch "$ROOT/src/lib.rs"
  ( cd "$ROOT" && cargo build --release --locked --target "$RUST_TARGET" --features wasm )
  "$WASM_BINDGEN_BIN" --target web --out-dir "$TMP_DIR" --out-name "$OUT_NAME" \
    --no-typescript "$WASM_PATH"
  REPRO_WASM_SHA="$(sha256sum "$TMP_DIR/ui_bg.wasm" | cut -d' ' -f1)"
  REPRO_JS_SHA="$(sha256sum "$TMP_DIR/ui.js" | cut -d' ' -f1)"
  [ "$WASM_SHA" = "$REPRO_WASM_SHA" ] || fail "wasm 해시가 재빌드에서 달라졌습니다"
  [ "$JS_SHA" = "$REPRO_JS_SHA" ] || fail "글루 해시가 재빌드에서 달라졌습니다"
  echo "재현성 확인 통과: wasm $WASM_SHA, js $JS_SHA"
fi

cat > "$OUT_DIR/build-info.json" <<JSON
{
  "schema": "chart-ui/wasm-build@1",
  "crate": "chart-ui",
  "target": "$RUST_TARGET",
  "wasmBindgen": "$ACTUAL_VERSION",
  "cargo": "$(cargo --version | cut -d' ' -f2)",
  "rustc": "$(rustc --version | cut -d' ' -f2)",
  "sealed": {
    "chartRendererCore": "chart-renderer 공개 API(render/redraw/state_json/scene_json/view_json/reset_view) 재사용, 렌더러 소스 수정 없음",
    "entryCrates": ["chart-entry-core", "chart-observation-core"]
  },
  "fixture": { "path": "verification/fixture-data.json", "sha256": "$FIXTURE_SHA" },
  "expectedPanels": { "path": "verification/expected-panels.json", "sha256": "$EXPECTED_SHA" },
  "verdictCases": { "path": "verification/verdict-cases.json", "sha256": "$VERDICT_CASES_SHA" },
  "stage3Fixtures": { "path": "verification/stage3-fixtures.json", "sha256": "$STAGE3_FIXTURES_SHA" },
  "expectedStage3": { "path": "verification/expected-stage3.json", "sha256": "$EXPECTED_STAGE3_SHA" },
  "expectedStage4": { "path": "verification/expected-stage4.json", "sha256": "$EXPECTED_STAGE4_SHA" },
  "expectedSector": { "path": "verification/expected-sector.json", "sha256": "$EXPECTED_SECTOR_SHA" },
  "expectedScreenerModel": { "path": "verification/expected-screener-model.json", "sha256": "$EXPECTED_SCREENER_SHA" },
  "expectedScreenerPanel": { "path": "verification/expected-screener-panel.json", "sha256": "$EXPECTED_SCREENER_PANEL_SHA" },
  "expectedResearch": { "path": "verification/expected-research.json", "sha256": "$EXPECTED_RESEARCH_SHA" },
  "expectedScreenerPrepare": { "path": "verification/expected-screener-prepare.json", "sha256": "$EXPECTED_PREPARE_SHA" },
  "expectedScreenerReview": { "path": "verification/expected-screener-review.json", "sha256": "$EXPECTED_REVIEW_SHA" },
  "expectedResearchMore": { "path": "verification/expected-research-more.json", "sha256": "$EXPECTED_RESEARCH_MORE_SHA" },
  "expectedResearchScenarios": { "path": "verification/expected-research-scenarios.json", "sha256": "$EXPECTED_RESEARCH_SCENARIOS_SHA" },
  "expectedChartLegend": { "path": "verification/expected-chart-legend.json", "sha256": "$EXPECTED_CHART_LEGEND_SHA" },
  "page": { "path": "web/index.html", "sha256": "$PAGE_SHA" },
  "wasm": { "path": "web/pkg/ui_bg.wasm", "sha256": "$WASM_SHA", "bytes": $(stat -c%s "$OUT_DIR/ui_bg.wasm") },
  "glue": { "path": "web/pkg/ui.js", "sha256": "$JS_SHA", "bytes": $(stat -c%s "$OUT_DIR/ui.js") }
}
JSON

echo "fixture sha256: $FIXTURE_SHA"
echo "expected sha256: $EXPECTED_SHA"
echo "wasm sha256: $WASM_SHA ($(stat -c%s "$OUT_DIR/ui_bg.wasm") bytes)"
echo "glue sha256: $JS_SHA ($(stat -c%s "$OUT_DIR/ui.js") bytes)"
echo "출력: $OUT_DIR"
