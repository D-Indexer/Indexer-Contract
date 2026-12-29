#!/usr/bin/env bash
# Restore every archived ledger entry owned by a given owner address.
#
# Usage: scripts/restore-owner.sh <owner> [network]
#
#   <owner>    Stellar account address (G...) whose ledger keys should be restored.
#   [network]  Network name understood by the Stellar CLI (default: testnet).
#
# The script computes every owner key with tools/ledger-keys, then submits a
# single RestoreFootprintOp transaction covering all of them. It is safe to run
# when nothing is archived: the transaction is a no-op in that case.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

usage() {
  echo "Usage: $0 <owner> [network]" >&2
  echo "  <owner>    Stellar account address (G...) whose ledger keys should be restored." >&2
  echo "  [network]  Network name understood by the Stellar CLI (default: testnet)." >&2
  exit 1
}

if [[ $# -lt 1 || $# -gt 2 ]]; then
  usage
fi

OWNER="$1"
NETWORK="${2:-testnet}"

if [[ -z "${OWNER}" ]]; then
  usage
fi

if ! command -v stellar >/dev/null 2>&1; then
  echo "error: the 'stellar' CLI is required but was not found in PATH" >&2
  exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "error: 'cargo' is required to build tools/ledger-keys" >&2
  exit 1
fi

echo "==> Computing ledger keys for owner ${OWNER}"
KEYS_JSON="$(cargo run --quiet --manifest-path "${REPO_ROOT}/tools/ledger-keys/Cargo.toml" -- "${OWNER}")"

if [[ -z "${KEYS_JSON}" ]]; then
  echo "error: tools/ledger-keys produced no output for ${OWNER}" >&2
  exit 1
fi

# tools/ledger-keys emits a JSON array of base64-encoded XDR ledger keys.
# Convert it to a comma-separated list of quoted strings for the CLI.
KEY_LIST="$(printf '%s' "${KEYS_JSON}" | tr -d '\n' | sed -e 's/^\[//' -e 's/\]$//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"

if [[ -z "${KEY_LIST}" ]]; then
  echo "No ledger keys found for ${OWNER}; nothing to restore."
  exit 0
fi

echo "==> Restoring ledger keys on ${NETWORK}"
stellar contract restore \
  --network "${NETWORK}" \
  --source "${OWNER}" \
  --key "${KEY_LIST}"

echo "==> Restore complete for ${OWNER} on ${NETWORK}"
</｜｜DSML｜｜ parameter>
</｜｜DSML｜｜ invoke>
</｜｜DSML｜｜ calls>