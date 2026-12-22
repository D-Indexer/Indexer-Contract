#!/usr/bin/env bash
# Lightweight mocked-CLI coverage for admin-op.sh argument assembly.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MOCK="$(mktemp -d)"; trap 'rm -rf "$MOCK"' EXIT
cat >"$MOCK/stellar" <<'SH'
#!/usr/bin/env bash
case "$1 $2" in
  "keys address") echo "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" ;;
  "contract invoke") printf '%s\n' "$*" ;;
  "tx sign") cat "$3" 2>/dev/null || true ;;
  *) echo "unexpected stellar call: $*" >&2; exit 1 ;;
esac
SH
chmod +x "$MOCK/stellar"
export PATH="$MOCK:$PATH" STELLAR="$MOCK/stellar"
export CONTRACT_ID="CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
export ADMIN_IDENTITY=admin
[[ "$("$ROOT/scripts/admin-op.sh" status)" == *get_pending_admin_changes* ]]
printf 'unsigned-envelope\n' >"$MOCK/envelope.xdr"
[[ "$("$ROOT/scripts/admin-op.sh" approve "$MOCK/envelope.xdr" signer)" == *unsigned-envelope* ]]
echo "admin-op mock checks passed"
