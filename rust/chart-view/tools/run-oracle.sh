#!/usr/bin/env bash
# Regenerate the recorded original behaviour, running the original twice and
# comparing the complete output before it is used. No product code runs this.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/../cases}"
CHECK="${2:-}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

run_into() {
  local dir="$1"
  mkdir -p "$dir"
  TZ=UTC node "$HERE/oracle.mjs" base > "$dir/base.json"
  for zone in UTC Asia/Seoul America/New_York; do
    TZ="$zone" node "$HERE/oracle.mjs" zone > "$dir/zone-${zone//\//_}.json"
  done
  TZ=UTC node "$HERE/oracle.mjs" interaction > "$dir/interaction.json"
  node "$HERE/merge-cases.mjs" "$dir" > "$dir/original.json"
}

run_into "$TMP/a"
run_into "$TMP/b"
diff -r "$TMP/a" "$TMP/b"

if [[ "$CHECK" == "--check" ]]; then
  diff -u "$OUT/original.json" "$TMP/a/original.json"
  echo "oracle cases are reproducible"
else
  mkdir -p "$OUT"
  cp "$TMP/a/original.json" "$OUT/original.json"
  echo "wrote $OUT/original.json"
fi
