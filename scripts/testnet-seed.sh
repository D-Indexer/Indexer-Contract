#!/usr/bin/env bash
# Restore deterministic testnet demo fixtures after a network reset.
# TESTNET_SEED_SECRET is salted with each record name and hashed before being
# passed to `stellar keys generate --seed`; no private material is committed.
# Reads precede every write, so this command is safe to re-run after a partial
# failure. Use --verify-only to verify without changing chain state.
set -Eeuo pipefail
trap 'echo "testnet-seed.sh: FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
DEPLOYMENT="${DEPLOYMENT:-deployments/testnet.json}"
SEED_FILE="${SEED_FILE:-deployments/testnet-seed.jsonl}"
STELLAR="${STELLAR:-stellar}"; VERIFY_ONLY=0
[[ "${1:-}" == "--verify-only" ]] && VERIFY_ONLY=1
for cmd in "$STELLAR" jq python3; do command -v "$cmd" >/dev/null 2>&1 || { echo "missing required command: $cmd" >&2; exit 1; }; done
[[ -s "$SEED_FILE" ]] || { echo "seed file is empty or missing: $SEED_FILE" >&2; exit 1; }
[[ -n "${TESTNET_SEED_SECRET:-}" ]] || { echo "TESTNET_SEED_SECRET must be set; refusing non-deterministic accounts" >&2; exit 1; }

CONTRACT_ID="$(jq -r .contract_id "$DEPLOYMENT")"
RPC_URL="$(jq -r .rpc_url "$DEPLOYMENT")"
PASSPHRASE="$(jq -r .network_passphrase "$DEPLOYMENT")"
ADMIN_IDENTITY="${STELLAR_IDENTITY:-folder-deployer}"
NET_ARGS=(--network testnet --rpc-url "$RPC_URL" --network-passphrase "$PASSPHRASE")
die() { echo "testnet-seed.sh: $*" >&2; exit 1; }
seed_for() { python3 - "$TESTNET_SEED_SECRET:$1" <<'PY'
import hashlib, sys
print(hashlib.sha256(sys.argv[1].encode()).hexdigest()[:32])
PY
}
address_for() { "$STELLAR" keys address "$1"; }
invoke() { local identity="$1"; shift; "$STELLAR" contract invoke --id "$CONTRACT_ID" --source "$identity" "${NET_ARGS[@]}" -- "$@"; }
ensure_identity() {
  local name="$1"
  if ! address_for "$name" >/dev/null 2>&1; then
    "$STELLAR" keys generate "$name" --seed "$(seed_for "$name")" "${NET_ARGS[@]}" >/dev/null
  fi
  "$STELLAR" keys fund "$name" "${NET_ARGS[@]}" >/dev/null 2>&1 || true
}
verify_user() {
  local name="$1" folder="$2" template="$3" cid="$4" address portfolio
  address="$(address_for "$name")"
  [[ "$(invoke "$ADMIN_IDENTITY" get_identity --owner "$address" | jq -r .)" == "$folder" ]] || die "identity mismatch for $name"
  [[ "$(invoke "$ADMIN_IDENTITY" get_folder --folder_name "$folder" | jq -r .)" == "$address" ]] || die "folder mismatch for $folder"
  portfolio="$(invoke "$ADMIN_IDENTITY" get_portfolio --owner "$address")"
  [[ "$(jq -r .template_id <<<"$portfolio")" == "$template" && "$(jq -r .ipfs_cid <<<"$portfolio")" == "$cid" ]] || die "portfolio mismatch for $name: $portfolio"
}

count=0
while IFS= read -r line || [[ -n "$line" ]]; do
  [[ -z "$line" ]] && continue
  name="$(jq -r .name <<<"$line")"; folder="$(jq -r .folder <<<"$line")"
  template="$(jq -r .template_id <<<"$line")"; cid="$(jq -r .ipfs_cid <<<"$line")"
  [[ "$name" != null && "$folder" != null && "$template" != null && "$cid" != null ]] || die "invalid seed record: $line"
  ensure_identity "$name"; address="$(address_for "$name")"
  if [[ "$VERIFY_ONLY" == 0 ]]; then
    if ! invoke "$ADMIN_IDENTITY" get_identity --owner "$address" >/dev/null 2>&1; then invoke "$name" claim_folder --owner "$address" --folder_name "$folder" >/dev/null; fi
    if ! invoke "$ADMIN_IDENTITY" get_portfolio --owner "$address" >/dev/null 2>&1; then invoke "$name" mint_portfolio --owner "$address" --template_id "$template" --ipfs_cid "$cid" >/dev/null; fi
    current="$(invoke "$ADMIN_IDENTITY" get_user_template --owner "$address" 2>/dev/null || true)"
    [[ "$current" == "$template" ]] || invoke "$name" set_user_template --owner "$address" --template_id "$template" >/dev/null
  fi
  verify_user "$name" "$folder" "$template" "$cid"; count=$((count + 1))
done < "$SEED_FILE"
echo "verified $count deterministic testnet seed users on $CONTRACT_ID"
