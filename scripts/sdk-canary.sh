#!/usr/bin/env bash
# sdk-canary.sh: run every canary step in the current checkout and record the
# results. Used by .github/workflows/sdk-canary.yml, once with the pinned SDK
# and CLI and once with the latest ones; scripts/sdk_canary.py compares them.
#
# Unlike sdk-compat.sh, a failing step does not stop the run: a broken build is
# the result this exists to report.
#
# Usage: ./scripts/sdk-canary.sh OUT_DIR [SDK_VERSION]
# With SDK_VERSION, the soroban-sdk pin in this checkout is REWRITTEN first, so
# only pass it in a throwaway checkout.
set -Eeuo pipefail

OUT="${1:?usage: sdk-canary.sh OUT_DIR [SDK_VERSION]}"
SDK_VERSION="${2:-}"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
WASM="$OUT/wasm/indexer_contract.wasm"

# step NAME COMMAND...: record the exit code in NAME.rc and output in NAME.log.
step() {
  local name="$1" rc=0
  shift
  echo "::group::$name: $*"
  "$@" 2>&1 | tee "$OUT/$name.log" || rc="${PIPESTATUS[0]}"
  echo "::endgroup::"
  echo "$rc" >"$OUT/$name.rc"
  echo "$name: exit $rc"
  return 0
}

passed() { [[ "$(cat "$OUT/$1.rc" 2>/dev/null)" == 0 ]]; }

lock() {
  if [[ -n "$SDK_VERSION" ]]; then
    python3 scripts/sdk_canary.py pin "$SDK_VERSION" && cargo update --workspace
  else
    cargo metadata --locked --format-version 1 >/dev/null
  fi
}

stellar --version | head -n 1 >"$OUT/cli.txt"
step lock lock
grep -m1 '^soroban-sdk' Cargo.toml | grep -oE '=[0-9][^"]*' | tr -d '=' >"$OUT/sdk.txt" || true
if passed lock; then
  step build stellar contract build --locked --optimize --package indexer-contract --out-dir "$OUT/wasm"
  step test cargo test --workspace --locked --no-fail-fast
  if passed build; then
    stat -c %s "$WASM" >"$OUT/wasm_size.txt"
    step interface python3 scripts/interface_snapshot.py generate --wasm "$WASM" --out "$OUT/interface.json"
  fi
fi
