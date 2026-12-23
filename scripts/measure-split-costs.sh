#!/usr/bin/env bash
# measure-split-costs.sh
#
# Reproducible cost comparison between the monolith contract and the
# three-contract spike (registry, templates, portfolio) using
# `stellar contract invoke --sim-only` against testnet.
#
# Usage:
#   scripts/measure-split-costs.sh [--out FILE] [--network testnet]
#
# Environment:
#   STELLAR_NETWORK        network name (default: testnet)
#   STELLAR_SOURCE         source account identity (default: default)
#   MONOLITH_ID            deployed monolith contract id (required)
#   REGISTRY_ID            deployed spike registry contract id (required)
#   TEMPLATES_ID           deployed spike templates contract id (required)
#   PORTFOLIO_ID           deployed spike portfolio contract id (required)
#   ADMIN                  admin address used for admin-gated calls (required)
#   TOKEN                  token contract id used for fee/royalty calls (optional)
#   TEMPLATE_ID            template id used for mint/update calls (optional)
#   PORTFOLIO_ARG          portfolio id used for update/recovery calls (optional)
#
# The script never mutates chain state: every invocation uses --sim-only.
# Output is a markdown table suitable for pasting into
# docs/runs/testnet-simulate-run.md.

set -euo pipefail

OUT=""
NETWORK="${STELLAR_NETWORK:-testnet}"
SOURCE="${STELLAR_SOURCE:-default}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out)
      OUT="${2:-}"
      shift 2
      ;;
    --network)
      NETWORK="${2:-}"
      shift 2
      ;;
    -h|--help)
      sed -n '2,30p' "$0"
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

require_env() {
  local name="$1"
  if [[ -z "${!name:-}" ]]; then
    echo "error: environment variable $name is required" >&2
    exit 2
  fi
}

require_env MONOLITH_ID
require_env REGISTRY_ID
require_env TEMPLATES_ID
require_env PORTFOLIO_ID
require_env ADMIN

if ! command -v stellar >/dev/null 2>&1; then
  echo "error: stellar CLI not found on PATH" >&2
  exit 2
fi

# Simulate a single invocation and print the resource summary as a
# pipe-delimited row: operation|contract|instructions|read_bytes|write_bytes|fee
simulate() {
  local operation="$1"
  local contract="$2"
  shift 2

  local raw
  if ! raw="$(stellar contract invoke \
      --network "$NETWORK" \
      --source "$SOURCE" \
      --id "$contract" \
      --sim-only \
      -- "$@" 2>&1)"; then
    echo "error: simulation failed for $operation on $contract" >&2
    echo "$raw" >&2
    return 1
  fi

  # The CLI emits a JSON resource summary on stderr/stdout depending on
  # version. Extract the first JSON object containing "cost".
  local json
  json="$(printf '%s\n' "$raw" | grep -E '^\s*\{' | head -n 1 || true)"
  if [[ -z "$json" ]]; then
    echo "error: no resource summary found for $operation on $contract" >&2
    echo "$raw" >&2
    return 1
  fi

  local instructions read_bytes write_bytes fee
  instructions="$(printf '%s' "$json" | sed -n 's/.*"instructions"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p')"
  read_bytes="$(printf '%s' "$json" | sed -n 's/.*"readBytes"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p')"
  write_bytes="$(printf '%s' "$json" | sed -n 's/.*"writeBytes"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p')"
  fee="$(printf '%s' "$json" | sed -n 's/.*"fee"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p')"

  printf '%s|%s|%s|%s|%s|%s\n' \
    "$operation" "$contract" "${instructions:-n/a}" "${read_bytes:-n/a}" \
    "${write_bytes:-n/a}" "${fee:-n/a}"
}

TEMPLATE_ID="${TEMPLATE_ID:-1}"
PORTFOLIO_ARG="${PORTFOLIO_ARG:-1}"

rows=()

# --- Monolith -------------------------------------------------------------
rows+=("$(simulate "claim" "$MONOLITH_ID" claim --admin "$ADMIN")")
rows+=("$(simulate "mint" "$MONOLITH_ID" mint --admin "$ADMIN" --template-id "$TEMPLATE_ID")")
rows+=("$(simulate "update" "$MONOLITH_ID" update --admin "$ADMIN" --portfolio-id "$PORTFOLIO_ARG")")
rows+=("$(simulate "claim_and_mint" "$MONOLITH_ID" claim_and_mint --admin "$ADMIN" --template-id "$TEMPLATE_ID")")
rows+=("$(simulate "execute_recovery" "$MONOLITH_ID" execute_recovery --admin "$ADMIN" --portfolio-id "$PORTFOLIO_ARG")")

# --- Spike: registry / templates / portfolio ------------------------------
rows+=("$(simulate "claim" "$REGISTRY_ID" claim --admin "$ADMIN")")
rows+=("$(simulate "mint" "$TEMPLATES_ID" mint --admin "$ADMIN" --template-id "$TEMPLATE_ID")")
rows+=("$(simulate "update" "$PORTFOLIO_ID" update --admin "$ADMIN" --portfolio-id "$PORTFOLIO_ARG")")
rows+=("$(simulate "claim_and_mint" "$REGISTRY_ID" claim_and_mint --admin "$ADMIN" --template-id "$TEMPLATE_ID")")
rows+=("$(simulate "execute_recovery" "$PORTFOLIO_ID" execute_recovery --admin "$ADMIN" --portfolio-id "$PORTFOLIO_ARG")")

{
  echo "# Testnet simulation costs (monolith vs. three-contract spike)"
  echo
  echo "Network: \`$NETWORK\`  "
  echo "Generated: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo
  echo "| Operation | Contract | Instructions | Read bytes | Write bytes | Fee (stroops) |"
  echo "| --- | --- | ---: | ---: | ---: | ---: |"
  for row in "${rows[@]}"; do
    IFS='|' read -r op contract instructions read_bytes write_bytes fee <<<"$row"
    echo "| $op | \`$contract\` | $instructions | $read_bytes | $write_bytes | $fee |"
  done
} > "${OUT:-/dev/stdout}"

if [[ -n "$OUT" ]]; then
  echo "wrote $OUT" >&2
fi
</｜｜DSML｜｜ parameter>
</｜｜DSML｜｜ invoke>
</｜｜DSML｜｜ calls>