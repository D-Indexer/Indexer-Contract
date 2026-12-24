#!/usr/bin/env bash
# Seeded-mutant check for the Kani proofs in src/money_core.rs.
#
# For each mutant: apply a single-bug source change, run the corresponding Kani
# harness, and require it to FAIL. A mutant that still verifies means the proof
# is vacuous. The original file is always restored.
set -euo pipefail
cd "$(dirname "$0")/.."

MUTANTS=(
  "split_preserves_total_and_floor|let treasury = amount.checked_sub(designer)?;|let treasury = amount.checked_sub(designer)?.checked_add(1)?;"
  "fee_picks_smallest_covering_tier|if label_len <= max_len {|if label_len >= max_len {"
  "validate_tiers_exact|max_len <= p|max_len < p"
  "validate_tiers_exact|count >= max_tiers|count > max_tiers"
  "renewal_expiry_is_checked|expiry.checked_add(delta)|Some(expiry.wrapping_add(delta))"
  "daily_withdraw_total_respects_cap|if total > cap {|if total > cap + 1 {"
  "withdrawable_never_negative_or_above_balance|balance > liabilities {|balance >= liabilities {"
  "accrue_rejects_overflow_and_negative|current.checked_add(delta)|Some(current.wrapping_add(delta))"
)

SOURCE=src/money_core.rs
BACKUP=$(mktemp)
cp "$SOURCE" "$BACKUP"
cleanup() { cp "$BACKUP" "$SOURCE"; rm -f "$BACKUP"; }
trap cleanup EXIT

for entry in "${MUTANTS[@]}"; do
  IFS='|' read -r harness from to <<<"$entry"
  cp "$BACKUP" "$SOURCE"
  python3 - "$SOURCE" "$from" "$to" <<'PY'
import sys
path, old, new = sys.argv[1], sys.argv[2], sys.argv[3]
text = open(path).read()
if old not in text:
    raise SystemExit(f"missing mutant anchor: {old!r}")
open(path, "w").write(text.replace(old, new, 1))
PY
  echo "== seeded mutant for ${harness}: ${from} -> ${to}"
  if cargo kani --package indexer-contract --harness "$harness"; then
    echo "ERROR: proof ${harness} passed against a seeded mutant" >&2
    exit 1
  fi
  echo "OK: ${harness} rejected the seeded mutant"
done
echo "All seeded mutants were rejected by their proofs."
