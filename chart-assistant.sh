#!/usr/bin/env bash
# 초보자 차트 보조기 실행기(Rust). 바탕화면 아이콘이 이 파일을 실행한다.
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
SERVER="$ROOT/rust/target/release/chart-assistant"
DESKTOP="$ROOT/rust/desktop/target/release/chart-assistant-desktop"
DB="${CHART_DB:-$ROOT/logs/market-cache.sqlite3}"
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/chart-assistant/desktop"
EXPORT="${XDG_DATA_HOME:-$HOME/.local/share}/chart-assistant/exports"
cd "$ROOT"
mkdir -p "$(dirname "$DB")" "$STATE" "$EXPORT"
if [ ! -x "$SERVER" ] || [ ! -x "$DESKTOP" ]; then
  echo "Rust 실행 파일이 없습니다." >&2
  echo "빌드: cd \"$ROOT\" && CARGO_TARGET_DIR=\"\$PWD/rust/target\" cargo build --release --manifest-path rust/Cargo.toml -p chart-assistant --bins" >&2
  echo "     cd rust/desktop && PKG_CONFIG_PATH=\"\$PWD/dev-env/pkgconfig\" cargo build --release" >&2
  exit 2
fi
exec "$DESKTOP" --server "$SERVER" --app --port "${CHART_PORT:-18735}" --db "$DB" --live --yahoo-budget 200 \
  --catalog "$ROOT/config/sector-catalog-v2.json" \
  --state-dir "$STATE" --export-dir "$EXPORT" --width 1440 --height 900 \
  --title "초보자 차트 보조기" "$@"
