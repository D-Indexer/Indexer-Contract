#!/usr/bin/env bash
# Fails if any workflow uses an action not pinned to a full commit SHA,
# or lacks a top-level `permissions:` block.
# Also verifies that contract-ci.yml triggers on `merge_group` so the
# merge queue actually runs CI for queued PRs.
set -euo pipefail

status=0
command -v actionlint >/dev/null 2>&1 && actionlint .github/workflows/* || true
for f in .github/workflows/*.yml .github/workflows/*.yaml; do
  [[ -e "$f" ]] || continue
  if ! grep -qE '^permissions:' "$f"; then
    echo "::error file=$f::missing top-level permissions"
    status=1
  fi
  while IFS= read -r line; do
    echo "::error file=$f::action not pinned to a commit SHA: $line"
    status=1
  done < <(grep -nE '^\s*(-\s+)?uses:\s*' "$f" | grep -vE 'uses:\s*\./' | grep -vE '@[0-9a-f]{40}(\s|$)' || true)
done

# The merge queue only works if CI runs on `merge_group` events.
ci_file=".github/workflows/contract-ci.yml"
if [[ -e "$ci_file" ]]; then
  if ! grep -qE '^\s*merge_group\s*:' "$ci_file"; then
    echo "::error file=$ci_file::missing merge_group trigger (required for the merge queue)"
    status=1
  fi
else
  echo "::error file=$ci_file::contract-ci.yml not found"
  status=1
fi

# The post-merge canary must exist and be well-formed (SHA pins and
# permissions are already enforced by the loop above).
canary_file=".github/workflows/main-canary.yml"
if [[ ! -e "$canary_file" ]]; then
  echo "::error file=$canary_file::main-canary.yml not found"
  status=1
fi

exit "$status"
