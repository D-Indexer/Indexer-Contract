#!/usr/bin/env bash
# Build and inspect timelocked admin operations without hiding signer steps.
#
# Commands:
#   queue add|remove ADDRESS
#   queue upgrade WASM_HASH [ATTESTATIONS_FILE]
#   status
#   approve UNSIGNED_XDR SIGNER [OUTPUT_XDR]
#   execute OP_ID | cancel OP_ID
#
# queue emits an unsigned envelope (stellar --build-only); approve adds one
# signature and can be repeated with the output of the prior invocation.
# The script never stores or prints secret keys. For upgrades, an optional
# attestation JSON object/array must contain the exact SHA-256 wasm hash.
set -Eeuo pipefail
trap 'echo "admin-op.sh: FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
STELLAR="${STELLAR:-stellar}"
NETWORK="${STELLAR_NETWORK:-testnet}"
RPC_URL="${STELLAR_RPC_URL:-https://soroban-testnet.stellar.org}"
PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Test SDF Network ; September 2015}"
CONTRACT_ID="${CONTRACT_ID:-${FOLDER_CONTRACT_ID:-}}"
ADMIN_IDENTITY="${ADMIN_IDENTITY:-folder-deployer}"
NET_ARGS=(--network "$NETWORK" --rpc-url "$RPC_URL" --network-passphrase "$PASSPHRASE")

die() { echo "admin-op.sh: $*" >&2; exit 1; }
command -v "$STELLAR" >/dev/null 2>&1 || die "stellar CLI is required"
[[ -n "$CONTRACT_ID" && "$CONTRACT_ID" =~ ^C[A-Z2-7]{55}$ ]] || die "CONTRACT_ID must be a valid contract address"
ADMIN_ADDRESS="${ADMIN_ADDRESS:-$($STELLAR keys address "$ADMIN_IDENTITY")}" || die "could not resolve ADMIN_IDENTITY"
[[ "$ADMIN_ADDRESS" =~ ^G[A-Z2-7]{55}$ ]] || die "ADMIN_ADDRESS must be a valid account address"

invoke() { "$STELLAR" contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" -- "$@"; }
invoke_read() { "$STELLAR" contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" --send=no -- "$@"; }
attested_hash() {
  local hash="$1" file="${2:-${RELEASE_ATTESTATIONS:-}}"
  [[ -n "$file" && -f "$file" ]] || die "upgrade requires an attestation file (pass its path as the third argument or RELEASE_ATTESTATIONS)"
  jq -e --arg hash "$hash" '
    if type == "array" then any(.[]; ((.wasm_hash // .sha256 // .hash) == $hash))
    else ((.wasm_hash // .sha256 // .hash) == $hash or (.attestations // []) | any(.[]; ((.wasm_hash // .sha256 // .hash) == $hash))) end
  ' "$file" >/dev/null || die "wasm hash is not present in release attestations: $hash"
}

cmd="${1:-}"; shift || true
case "$cmd" in
  queue)
    op="${1:-}"; value="${2:-}"; shift 2 || true
    case "$op" in
      add|remove)
        [[ "$value" =~ ^G[A-Z2-7]{55}$ ]] || die "$op target must be a valid account address"
        encoded_op="$op"; summary="$op admin $value" ;;
      upgrade)
        [[ "$value" =~ ^[0-9a-fA-F]{64}$ ]] || die "upgrade value must be a 32-byte hex wasm hash"
        attested_hash "${value,,}" "${1:-}"
        encoded_op="{\"Upgrade\":\"${value,,}\"}"; summary="upgrade wasm ${value,,}" ;;
      *) die "usage: $0 queue add|remove ADDRESS | queue upgrade WASM_HASH [ATTESTATIONS_FILE]" ;;
    esac
    echo "operation: $summary"
    echo "contract:  $CONTRACT_ID"
    echo "admin:     $ADMIN_ADDRESS"
    echo "network:   $NETWORK"
    echo "unsigned XDR:"
    if [[ "$op" == upgrade ]]; then
      "$STELLAR" contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" --build-only -- queue_admin_change --admin "$ADMIN_ADDRESS" --op "$encoded_op" --target "$ADMIN_ADDRESS"
    else
      "$STELLAR" contract invoke --id "$CONTRACT_ID" --source "$ADMIN_IDENTITY" "${NET_ARGS[@]}" --build-only -- queue_admin_change --admin "$ADMIN_ADDRESS" --op "$encoded_op" --target "$value"
    fi
    ;;
  status)
    echo "pending admin changes for $CONTRACT_ID ($NETWORK):"
    invoke_read get_pending_admin_changes
    ;;
  approve)
    xdr="${1:-}"; signer="${2:-}"; output="${3:-}"
    [[ -f "$xdr" ]] || die "unsigned XDR file not found: $xdr"
    [[ -n "$signer" ]] || die "approve requires a signer identity"
    if [[ -n "$output" ]]; then
      "$STELLAR" tx sign "$xdr" --sign-with-key "$signer" "${NET_ARGS[@]}" >"$output"
      echo "signed XDR: $output"
    else
      "$STELLAR" tx sign "$xdr" --sign-with-key "$signer" "${NET_ARGS[@]}"
    fi
    ;;
  execute|cancel)
    op_id="${1:-}"; [[ "$op_id" =~ ^[0-9]+$ ]] || die "$cmd requires a numeric operation ID"
    echo "$cmd admin change $op_id on $CONTRACT_ID"
    invoke "${cmd}_admin_change" --admin "$ADMIN_ADDRESS" --op_id "$op_id"
    ;;
  *) die "usage: $0 queue|status|approve|execute|cancel ..." ;;
esac
