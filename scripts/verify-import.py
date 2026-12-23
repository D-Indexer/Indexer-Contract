#!/usr/bin/env python3
"""Verify that a freshly imported contract matches an exported state snapshot.

This script re-reads the state of a contract deployment (the "new" contract
that was populated via ``import_batch``) and compares it against a canonical
JSONL snapshot produced by ``tools/state-export``. It also recomputes the
Merkle root over the snapshot and checks it against the root recorded on the
contract during import.

Exit codes:
    0  Verification succeeded (all records match and the Merkle root matches).
    1  Verification failed (a mismatch was found).
    2  Usage / configuration error (bad arguments, unreadable files, RPC error).

The script is intentionally dependency-light: it only uses the Python standard
library plus an optional ``stellar``/``soroban`` CLI invocation for RPC access.
If a local RPC endpoint is provided via ``--rpc-url`` the script will shell out
to the ``stellar`` CLI to read ledger entries; otherwise it can operate purely
on the snapshot + a locally supplied contract state dump (``--contract-state``).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Tuple


# ---------------------------------------------------------------------------
# Canonicalisation & Merkle helpers
# ---------------------------------------------------------------------------

def canonical_json(obj: Any) -> str:
    """Return a deterministic JSON encoding used for hashing and comparison."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def leaf_hash(record: Dict[str, Any]) -> str:
    """Hash a single snapshot record into a Merkle leaf."""
    return sha256_hex(canonical_json(record).encode("utf-8"))


def merkle_root(leaves: Iterable[str]) -> str:
    """Compute a binary Merkle root over hex-encoded leaf hashes.

    An empty set of leaves yields the SHA-256 of the empty byte string, which
    matches the convention used by ``tools/state-export``.
    """
    level: List[str] = list(leaves)
    if not level:
        return sha256_hex(b"")

    while len(level) > 1:
        next_level: List[str] = []
        for i in range(0, len(level), 2):
            left = level[i]
            right = level[i + 1] if i + 1 < len(level) else left
            combined = bytes.fromhex(left) + bytes.fromhex(right)
            next_level.append(sha256_hex(combined))
        level = next_level
    return level[0]


# ---------------------------------------------------------------------------
# Snapshot loading
# ---------------------------------------------------------------------------

@dataclass
class Snapshot:
    records: List[Dict[str, Any]] = field(default_factory=list)
    declared_root: Optional[str] = None

    def computed_root(self) -> str:
        return merkle_root(leaf_hash(r) for r in self.records)


def load_snapshot(path: Path) -> Snapshot:
    """Load a canonical JSONL snapshot.

    The snapshot format is one JSON object per line. A trailing metadata line
    of the form ``{"__meta__": {"merkle_root": "..."}}`` is recognised and
    stripped from the record set.
    """
    if not path.exists():
        raise FileNotFoundError(f"snapshot not found: {path}")

    snap = Snapshot()
    with path.open("r", encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, start=1):
            line = raw.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"invalid JSON on line {lineno} of {path}: {exc}") from exc

            if isinstance(obj, dict) and "__meta__" in obj:
                meta = obj["__meta__"]
                if isinstance(meta, dict) and "merkle_root" in meta:
                    snap.declared_root = str(meta["merkle_root"])
                continue

            if not isinstance(obj, dict):
                raise ValueError(f"line {lineno} of {path} is not a JSON object")
            snap.records.append(obj)

    return snap


# ---------------------------------------------------------------------------
# Contract state reading
# ---------------------------------------------------------------------------

def read_contract_state_from_file(path: Path) -> List[Dict[str, Any]]:
    """Read a contract state dump (JSONL) produced by the verification harness."""
    if not path.exists():
        raise FileNotFoundError(f"contract state file not found: {path}")
    records: List[Dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, start=1):
            line = raw.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(
                    f"invalid JSON on line {lineno} of {path}: {exc}"
                ) from exc
            if isinstance(obj, dict) and "__meta__" in obj:
                continue
            records.append(obj)
    return records


def read_contract_state_via_rpc(
    rpc_url: str,
    contract_id: str,
    network_passphrase: str,
    keys: List[str],
) -> List[Dict[str, Any]]:
    """Read ledger entries for the given keys through the ``stellar`` CLI.

    This shells out to ``stellar contract read`` (or ``stellar ledger entry``)
    and parses the returned JSON. It is intentionally tolerant of the exact
    CLI shape so it can be adapted to the installed version.
    """
    records: List[Dict[str, Any]] = []
    for key in keys:
        cmd = [
            "stellar",
            "contract",
            "read",
            "--id",
            contract_id,
            "--key",
            key,
            "--rpc-url",
            rpc_url,
            "--network-passphrase",
            network_passphrase,
            "--output",
            "json",
        ]
        proc = subprocess.run(cmd, capture_output=True, text=True)
        if proc.returncode != 0:
            raise RuntimeError(
                f"stellar CLI failed for key {key!r}: {proc.stderr.strip()}"
            )
        try:
            payload = json.loads(proc.stdout)
        except json.JSONDecodeError as exc:
            raise RuntimeError(
                f"could not parse stellar CLI output for key {key!r}: {exc}"
            ) from exc
        records.append({"key": key, "value": payload})
    return records


# ---------------------------------------------------------------------------
# Comparison
# ---------------------------------------------------------------------------

def normalise_record(record: Dict[str, Any]) -> Dict[str, Any]:
    """Normalise a record for comparison, dropping volatile fields."""
    volatile = {"ledger", "last_modified_ledger", "tx_hash", "timestamp"}
    return {k: v for k, v in record.items() if k not in volatile}


def index_records(records: Iterable[Dict[str, Any]]) -> Dict[str, Dict[str, Any]]:
    """Index records by their canonical key field."""
    indexed: Dict[str, Dict[str, Any]] = {}
    for rec in records:
        key = rec.get("key")
        if key is None:
            key = canonical_json(normalise_record(rec))
        indexed[str(key)] = normalise_record(rec)
    return indexed


def compare_states(
    expected: List[Dict[str, Any]],
    actual: List[Dict[str, Any]],
) -> Tuple[bool, List[str]]:
    """Compare expected (snapshot) and actual (contract) record sets."""
    errors: List[str] = []
    exp_idx = index_records(expected)
    act_idx = index_records(actual)

    missing = sorted(set(exp_idx) - set(act_idx))
    extra = sorted(set(act_idx) - set(exp_idx))

    for key in missing:
        errors.append(f"missing in contract: {key}")
    for key in extra:
        errors.append(f"unexpected in contract: {key}")

    for key in sorted(set(exp_idx) & set(act_idx)):
        if exp_idx[key] != act_idx[key]:
            errors.append(
                f"value mismatch for {key}:\n"
                f"  expected: {canonical_json(exp_idx[key])}\n"
                f"  actual:   {canonical_json(act_idx[key])}"
            )

    return (len(errors) == 0), errors


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def parse_args(argv: Optional[List[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify an imported contract against an exported snapshot."
    )
    parser.add_argument(
        "--snapshot",
        required=True,
        type=Path,
        help="Path to the canonical JSONL snapshot produced by tools/state-export.",
    )
    parser.add_argument(
        "--contract-state",
        type=Path,
        help="Path to a JSONL dump of the new contract's state (offline mode).",
    )
    parser.add_argument(
        "--rpc-url",
        help="RPC URL of the network hosting the new contract (RPC mode).",
    )
    parser.add_argument(
        "--contract-id",
        help="Contract ID of the new deployment (RPC mode).",
    )
    parser.add_argument(
        "--network-passphrase",
        default="Test SDF Network ; September 2015",
        help="Network passphrase for the RPC endpoint.",
    )
    parser.add_argument(
        "--expected-root",
        help="Override the Merkle root expected on-chain (defaults to snapshot meta).",
    )
    parser.add_argument(
        "--on-chain-root",
        help="Merkle root recorded on the new contract (RPC/offline mode).",
    )
    parser.add_argument(
        "--quiet",
        action="store_true",
        help="Only print errors and the final status.",
    )
    return parser.parse_args(argv)


def main(argv: Optional[List[str]] = None) -> int:
    args = parse_args(argv)

    try:
        snapshot = load_snapshot(args.snapshot)
    except (FileNotFoundError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if not snapshot.records:
        print("error: snapshot contains no records", file=sys.stderr)
        return 2

    # Determine the expected Merkle root.
    expected_root = args.expected_root or snapshot.declared_root
    computed_root = snapshot.computed_root()
    if expected_root is None:
        expected_root = computed_root
    elif expected_root != computed_root:
        print(
            "error: snapshot Merkle root mismatch:\n"
            f"  declared: {expected_root}\n"
            f"  computed: {computed_root}",
            file=sys.stderr,
        )
        return 1

    # Load the actual contract state.
    try:
        if args.contract_state:
            actual_records = read_contract_state_from_file(args.contract_state)
        elif args.rpc_url and args.contract_id:
            keys = [str(r.get("key")) for r in snapshot.records if r.get("key") is not None]
            if not keys:
                print(
                    "error: snapshot records have no 'key' field; cannot query RPC",
                    file=sys.stderr,
                )
                return 2
            actual_records = read_contract_state_via_rpc(
                args.rpc_url,
                args.contract_id,
                args.network_passphrase,
                keys,
            )
        else:
            print(
                "error: provide either --contract-state or both --rpc-url and --contract-id",
                file=sys.stderr,
            )
            return 2
    except (FileNotFoundError, ValueError, RuntimeError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    # Compare record sets.
    ok, errors = compare_states(snapshot.records, actual_records)

    # Compare the on-chain root if provided.
    if args.on_chain_root is not None:
        if args.on_chain_root != expected_root:
            ok = False
            errors.append(
                "on-chain Merkle root mismatch:\n"
                f"  expected: {expected_root}\n"
                f"  on-chain: {args.on_chain_root}"
            )

    if not args.quiet:
        print(f"snapshot records: {len(snapshot.records)}")
        print(f"contract records: {len(actual_records)}")
        print(f"merkle root:      {expected_root}")

    if ok:
        print("OK: imported contract matches snapshot")
        return 0

    print("FAIL: verification found mismatches", file=sys.stderr)
    for err in errors:
        print(f"  - {err}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
</｜｜DSML｜｜ parameter>
</｜｜DSML｜｜ invoke>
</｜｜DSML｜｜ calls>