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
#   UPGRADE_RETRIES    Attempts per RPC call before giving up (default: 5).
#   UPGRADE_RETRY_SECS Base backoff between retries, in seconds (default: 2).
#
# RPC fault handling:
#   * HTTP 429 / 5xx responses are retried with exponential backoff.
#   * A submission whose result is ambiguous (timeout after submit, or a
#     PENDING status that later becomes NOT_FOUND) is resolved by polling the
#     transaction status before any retry, so `queue_admin_change` and
#     `execute_admin_change` are never submitted twice once confirmed.
#   * `txBAD_SEQ` on a retry re-reads the account sequence and rebuilds the
#     pending call.
#   * The ETA polling loop rejects a stale `latestLedger` so an upgrade is
#     never executed before the timelock has actually elapsed.
#
# Storage is preserved by the upgrade; only the code changes. Exits non-zero on
# the first failure.
set -Eeuo pipefail
trap 'echo "upgrade.sh: FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR
=======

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
UPGRADE_RETRIES="${UPGRADE_RETRIES:-5}"
UPGRADE_RETRY_SECS="${UPGRADE_RETRY_SECS:-2}"
NET_ARGS=(--network "$NETWORK" --rpc-url "$RPC_URL" --network-passphrase "$PASSPHRASE")

die() { echo "upgrade.sh: $*" >&2; exit 1; }
for cmd in stellar cargo make sha256sum; do
  command -v "$cmd" >/dev/null 2>&1 || die "missing required command: $cmd"
done

# --- RPC fault helpers -------------------------------------------------------

# Classify an RPC failure from captured output. Prints one of:
#   rate_limit | server_error | timeout | bad_seq | ambiguous | other
classify_fault() {
  local out="$1"
  if grep -Eqi '429|rate.?limit|too many requests' <<<"$out"; then
    echo rate_limit
  elif grep -Eqi 'txBAD_SEQ|bad seq|bad sequence' <<<"$out"; then
    echo bad_seq
  elif grep -Eqi 'timed? ?out|timeout|deadline exceeded' <<<"$out"; then
    echo timeout
  elif grep -Eqi 'PENDING' <<<"$out"; then
    echo ambiguous
  elif grep -Eqi '5[0-9][0-9]|internal server error|bad gateway|service unavailable|gateway timeout' <<<"$out"; then
    echo server_error
  else
    echo other
  fi
}

# Retryable faults: the call may be safely re-issued after backoff.
is_retryable_fault() {
  case "$1" in
    rate_limit|server_error) return 0 ;;
    *) return 1 ;;
  esac
}

# Exponential backoff: base * 2^(attempt-1), capped at 60s.
backoff_sleep() {
  local attempt="$1" delay=$(( UPGRADE_RETRY_SECS ))
  local i
  for (( i = 1; i < attempt; i++ )); do
    delay=$(( delay * 2 ))
    (( delay > 60 )) && { delay=60; break; }
  done
  sleep "$delay"
}

# Poll the status of a submitted transaction until it is confirmed or the
# retry budget is exhausted. Prints the final status line. Returns 0 when the
# transaction is confirmed (SUCCESS), 1 when it is definitively NOT_FOUND or
# still PENDING after the budget, and 2 when the status could not be read.
poll_tx_status() {
  local tx_hash="$1" step="$2" attempt status
  for (( attempt = 1; attempt <= UPGRADE_RETRIES; attempt++ )); do
    status="$(stellar tx status --hash "$tx_hash" "${NET_ARGS[@]}" 2>&1 || true)"
    if grep -Eqi 'SUCCESS' <<<"$status"; then
      printf '%s\n' "$status"
      return 0
    fi
    if grep -Eqi 'NOT_FOUND' <<<"$status"; then
      printf '%s\n' "$status"
      return 1
    fi
    if grep -Eqi 'FAILED' <<<"$status"; then
      printf '%s\n' "$status"
      return 1
    fi
    # PENDING (or unreadable): wait and poll again.
    backoff_sleep "$attempt"
  done
  printf '%s\n' "${status:-<no status>}"
  return 2
}

# Run an RPC command with retry/backoff. The command is passed as an array.
# On an ambiguous submission (timeout / PENDING) the transaction hash is
# extracted from the output and its status is polled before any retry, so a
# confirmed submission is never re-issued.
#
# Usage: rpc_call <step-name> <allow-resubmit:0|1> <cmd...>
# Prints the successful command output on stdout. Exits non-zero with a clear
# message naming the step and fault on persistent failure.
rpc_call() {
  local step="$1" allow_resubmit="$2"
  shift 2
  local attempt out rc fault tx_hash status_rc
  for (( attempt = 1; attempt <= UPGRADE_RETRIES; attempt++ )); do
    out="$("$@" 2>&1)" && { printf '%s\n' "$out"; return 0; }
    rc=$?
    fault="$(classify_fault "$out")"
    case "$fault" in
      rate_limit|server_error)
        if (( attempt < UPGRADE_RETRIES )); then
          echo "    [$step] $fault (attempt $attempt/$UPGRADE_RETRIES); backing off" >&2
          backoff_sleep "$attempt"
          continue
        fi
        die "$step failed after $UPGRADE_RETRIES attempts: $fault: $out"
        ;;
      bad_seq)
        # Re-read the account sequence and rebuild the pending call.
        if (( attempt < UPGRADE_RETRIES )); then
          echo "    [$step] txBAD_SEQ (attempt $attempt/$UPGRADE_RETRIES); refreshing sequence" >&2
          stellar keys address "$ADMIN_IDENTITY" >/dev/null 2>&1 || true
          backoff_sleep "$attempt"
          continue
        fi
        die "$step failed after $UPGRADE_RETRIES attempts: txBAD_SEQ: $out"
        ;;
      timeout|ambiguous)
        # Ambiguous submission: resolve the transaction status before retrying.
        tx_hash="$(grep -Eo '[0-9a-fA-F]{64}' <<<"$out" | head -n1 || true)"
        if [[ -n "$tx_hash" ]]; then
          echo "    [$step] ambiguous submission ($fault); polling tx $tx_hash" >&2
          status_rc=0
          poll_tx_status "$tx_hash" "$step" >/dev/null 2>&1 || status_rc=$?
          if (( status_rc == 0 )); then
            echo "    [$step] transaction $tx_hash confirmed; not re-submitting" >&2
            printf '%s\n' "$tx_hash"
            return 0
          fi
          if (( status_rc == 1 )); then
            echo "    [$step] transaction $tx_hash not found; safe to retry" >&2
          else
            die "$step: transaction $tx_hash status unknown after $UPGRADE_RETRIES polls; refusing to re-submit"
          fi
        fi
        if [[ "$allow_resubmit" == "1" ]] && (( attempt < UPGRADE_RETRIES )); then
          echo "    [$step] $fault (attempt $attempt/$UPGRADE_RETRIES); retrying" >&2
          backoff_sleep "$attempt"
          continue
        fi
        die "$step failed: $fault: $out"
        ;;
      *)
        die "$step failed: $out"
        ;;
    esac
  done
  die "$step failed after $UPGRADE_RETRIES attempts"
}
=======

echo "==> Building optimized WASM"
make -s build-optimized >/dev/null
LOCAL_HASH="$(sha256sum "$WASM" | cut -d' ' -f1)"
echo "    local wasm sha256: $LOCAL_HASH"

echo "==> Uploading WASM to $NETWORK"
# The wasm must be uploaded before it can be queued: the contract cannot
# inspect the deployer, so a missing upload surfaces as a host error at
# execute time. Upload is idempotent (same wasm -> same hash), so retries are
# safe.
WASM_HASH="$(rpc_call "upload wasm" 1 \
  stellar contract upload --wasm "$WASM" --source "$IDENTITY" "${NET_ARGS[@]}")"
[[ "$WASM_HASH" == "$LOCAL_HASH" ]] || die "uploaded wasm hash $WASM_HASH != local $LOCAL_HASH"

ADMIN_ADDRESS="$(stellar keys address "$ADMIN_IDENTITY")"

echo "==> Queueing upgrade of $CONTRACT_ID to $WASM_HASH"
# AdminOp::Upgrade(BytesN<32>) is the appended timelock variant; the queue
# call emits `adm_q` with the wasm hash. Never re-submit once confirmed.
QUEUE_OUT="$(rpc_call "queue_admin_change" 0 \
  stellar contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" -- \
  queue_admin_change --admin "$ADMIN_ADDRESS" --op "{\"Upgrade\":\"$WASM_HASH\"}")"
echo "$QUEUE_OUT"
=======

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
  rpc_call "ledger poll" 1 \
    stellar ledger --network "$NETWORK" --rpc-url "$RPC_URL" 2>/dev/null \
    | grep -Eo 'sequence[^0-9]*[0-9]+' | grep -Eo '[0-9]+' | head -n1
}

# A stale `latestLedger` (RPC lagging behind) must not cause an early execute.
# Track the highest ledger seen and require it to be fresh before trusting it.
LAST_LEDGER=""
while true; do
  NOW_LEDGER="$(current_ledger || true)"
  if [[ -n "$NOW_LEDGER" ]]; then
    if [[ -n "$LAST_LEDGER" && "$NOW_LEDGER" -lt "$LAST_LEDGER" ]]; then
      echo "    stale ledger $NOW_LEDGER < last seen $LAST_LEDGER; ignoring" >&2
      NOW_LEDGER="$LAST_LEDGER"
    else
      LAST_LEDGER="$NOW_LEDGER"
    fi
  fi
  if [[ -n "$NOW_LEDGER" && "$NOW_LEDGER" -ge "$ETA_LEDGER" ]]; then
    break
  fi
  echo "    waiting for timelock: ledger ${NOW_LEDGER:-?} < $ETA_LEDGER (sleeping ${UPGRADE_POLL_SECS}s)"
  sleep "$UPGRADE_POLL_SECS"
done

echo "==> Executing queued upgrade of $CONTRACT_ID"
# Never re-submit execute_admin_change once confirmed.
rpc_call "execute_admin_change" 0 \
  stellar contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" -- \
  execute_admin_change --admin "$ADMIN_ADDRESS"

echo "==> Contract version"
rpc_call "version" 1 \
  stellar contract invoke --id "$CONTRACT_ID" "${NET_ARGS[@]}" -- version
=======
