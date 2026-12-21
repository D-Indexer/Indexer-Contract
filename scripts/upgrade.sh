#!/usr/bin/env bash
# upgrade.sh — upload a new wasm and upgrade an existing Folder contract
# through the admin timelock.
#
# Usage: ./scripts/upgrade.sh <contract_id> [testnet|mainnet]
#
# The upgrade is a two-step, timelocked operation:
#   1. The wasm is uploaded and its hash is queued with
#      `queue_admin_change` (AdminOp::Upgrade(wasm_hash)). This emits `adm_q`
#      with the hash so monitors and users can fetch the wasm and verify it
#      with `make verify-deployment`.
#   2. After the timelock ETA has passed, `execute_admin_change` swaps the
#      code and emits `upgraded` with [old_version, new_wasm_hash].
#
# There is no single-transaction upgrade path: the direct `upgrade` entry
# point has been removed.
#
# Environment (all optional):
#   STELLAR_IDENTITY   Identity that pays for the upload (default: folder-deployer).
#   ADMIN_IDENTITY     Identity that signs the queue/execute calls; must be an
#                      admin of the contract (default: $STELLAR_IDENTITY).
#   STELLAR_RPC_URL    RPC endpoint (default: the network's public RPC).
#   UPGRADE_WAIT       Set to 0 to queue only and exit without waiting for the
#                      timelock ETA (default: 1).
#   UPGRADE_POLL_SECS  Seconds between ETA checks while waiting (default: 30).
#
# Storage is preserved by the upgrade; only the code changes. Exits non-zero on
# the first failure.
set -Eeuo pipefail
trap 'echo "upgrade.sh: FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR

CONTRACT_ID="${1:-}"
NETWORK="${2:-testnet}"
if [[ -z "$CONTRACT_ID" ]]; then
  echo "Usage: $0 <contract_id> [testnet|mainnet]" >&2
  exit 1
fi
case "$NETWORK" in
  testnet)
    DEFAULT_RPC_URL="https://soroban-testnet.stellar.org"
    PASSPHRASE="Test SDF Network ; September 2015"
    ;;
  mainnet)
    DEFAULT_RPC_URL="https://mainnet.sorobanrpc.com"
    PASSPHRASE="Public Global Stellar Network ; September 2015"
    ;;
  *)
    echo "Unsupported network: $NETWORK. Expected 'testnet' or 'mainnet'." >&2
    exit 1
    ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

IDENTITY="${STELLAR_IDENTITY:-folder-deployer}"
ADMIN_IDENTITY="${ADMIN_IDENTITY:-$IDENTITY}"
RPC_URL="${STELLAR_RPC_URL:-$DEFAULT_RPC_URL}"
WASM="target/stellar/indexer_contract.wasm"
UPGRADE_WAIT="${UPGRADE_WAIT:-1}"
UPGRADE_POLL_SECS="${UPGRADE_POLL_SECS:-30}"
NET_ARGS=(--network "$NETWORK" --rpc-url "$RPC_URL" --network-passphrase "$PASSPHRASE")

die() { echo "upgrade.sh: $*" >&2; exit 1; }
for cmd in stellar cargo make sha256sum; do
  command -v "$cmd" >/dev/null 2>&1 || die "missing required command: $cmd"
done

echo "==> Building optimized WASM"
make -s build-optimized >/dev/null
LOCAL_HASH="$(sha256sum "$WASM" | cut -d' ' -f1)"
echo "    local wasm sha256: $LOCAL_HASH"

echo "==> Uploading WASM to $NETWORK"
# The wasm must be uploaded before it can be queued: the contract cannot
# inspect the deployer, so a missing upload surfaces as a host error at
# execute time.
WASM_HASH="$(stellar contract upload --wasm "$WASM" --source "$IDENTITY" "${NET_ARGS[@]}")"
[[ "$WASM_HASH" == "$LOCAL_HASH" ]] || die "uploaded wasm hash $WASM_HASH != local $LOCAL_HASH"

ADMIN_ADDRESS="$(stellar keys address "$ADMIN_IDENTITY")"

echo "==> Queueing upgrade of $CONTRACT_ID to $WASM_HASH"
# AdminOp::Upgrade(BytesN<32>) is the appended timelock variant; the queue
# call emits `adm_q` with the wasm hash.
QUEUE_OUT="$(stellar contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" -- \
  queue_admin_change --admin "$ADMIN_ADDRESS" --op "{\"Upgrade\":\"$WASM_HASH\"}")"
echo "$QUEUE_OUT"

if [[ "$UPGRADE_WAIT" == "0" ]]; then
  echo "==> Queued only (UPGRADE_WAIT=0); re-run without UPGRADE_WAIT=0 after the timelock ETA."
  exit 0
fi

# The queue call returns the ETA as a ledger sequence number. Wait until the
# network has reached it before executing.
ETA_LEDGER="$(printf '%s\n' "$QUEUE_OUT" | grep -Eo '[0-9]+' | tail -n1 || true)"
[[ -n "$ETA_LEDGER" ]] || die "could not parse timelock ETA from queue output: $QUEUE_OUT"
echo "    timelock ETA ledger: $ETA_LEDGER"

current_ledger() {
  stellar ledger --network "$NETWORK" --rpc-url "$RPC_URL" 2>/dev/null \
    | grep -Eo 'sequence[^0-9]*[0-9]+' | grep -Eo '[0-9]+' | head -n1
}

while true; do
  NOW_LEDGER="$(current_ledger || true)"
  if [[ -n "$NOW_LEDGER" && "$NOW_LEDGER" -ge "$ETA_LEDGER" ]]; then
    break
  fi
  echo "    waiting for timelock: ledger ${NOW_LEDGER:-?} < $ETA_LEDGER (sleeping ${UPGRADE_POLL_SECS}s)"
  sleep "$UPGRADE_POLL_SECS"
done

echo "==> Executing queued upgrade of $CONTRACT_ID"
stellar contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" -- \
  execute_admin_change --admin "$ADMIN_ADDRESS"

echo "==> Contract version"
stellar contract invoke --id "$CONTRACT_ID" "${NET_ARGS[@]}" -- version
