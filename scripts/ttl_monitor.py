#!/usr/bin/env python3
"""Report and extend TTLs of the contract's critical ledger entries.

Reads `liveUntilLedgerSeq` for the contract instance, the wasm code entry,
`DataKey::TemplateList` and every `DataKey::Template(id)` via the RPC
`getLedgerEntries` method, prints the days remaining and runs
`stellar contract extend` for entries below `--threshold-days`.

Usage:
  scripts/ttl_monitor.py --threshold-days 30 --extend-days 90 \
      [--deployment deployments/testnet.json] [--source deployer] [--dry-run]
"""

import argparse
import base64
import json
import os
import struct
import subprocess
import sys
import urllib.request

LEDGER_SECONDS = 5
LEDGERS_PER_DAY = 86400 // LEDGER_SECONDS

# XDR discriminants (Stellar-ledger-entries.x / Stellar-contract.x)
LEDGER_KEY_CONTRACT_DATA = 6
LEDGER_KEY_CONTRACT_CODE = 7
SC_ADDRESS_TYPE_CONTRACT = 1
SCV_U32 = 3
SCV_SYMBOL = 15
SCV_VEC = 16
SCV_LEDGER_KEY_CONTRACT_INSTANCE = 20
DURABILITY_PERSISTENT = 1

_B32 = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"


def _u32(n):
    return struct.pack(">I", n)


def _opaque(b):
    return _u32(len(b)) + b + b"\x00" * (-len(b) % 4)


def decode_contract_id(strkey):
    """Return the 32-byte contract hash from a `C...` strkey."""
    bits = "".join(format(_B32.index(c), "05b") for c in strkey)
    raw = bytes(int(bits[i : i + 8], 2) for i in range(0, len(bits) - 7, 8))
    if len(raw) != 35 or raw[0] != 2 << 3:
        raise ValueError(f"not a contract strkey: {strkey}")
    return raw[1:33]


def scval_symbol(s):
    return _u32(SCV_SYMBOL) + _opaque(s.encode())


def scval_u32(n):
    return _u32(SCV_U32) + _u32(n)


def scval_vec(items):
    return _u32(SCV_VEC) + _u32(1) + _u32(len(items)) + b"".join(items)


def scval_instance():
    return _u32(SCV_LEDGER_KEY_CONTRACT_INSTANCE)


def datakey_template_list():
    return scval_vec([scval_symbol("TemplateList")])


def datakey_template(template_id):
    return scval_vec([scval_symbol("Template"), scval_u32(template_id)])


def ledger_key_contract_data(contract_id, key_scval):
    return (
        _u32(LEDGER_KEY_CONTRACT_DATA)
        + _u32(SC_ADDRESS_TYPE_CONTRACT)
        + decode_contract_id(contract_id)
        + key_scval
        + _u32(DURABILITY_PERSISTENT)
    )


def ledger_key_contract_code(wasm_hash_hex):
    return _u32(LEDGER_KEY_CONTRACT_CODE) + bytes.fromhex(wasm_hash_hex)


def b64(b):
    return base64.b64encode(b).decode()


def build_targets(deployment):
    """Return [(label, ledger_key_b64, extend_args)] for the critical entries."""
    cid = deployment["contract_id"]
    targets = [
        ("instance", ledger_key_contract_data(cid, scval_instance()), ["--id", cid]),
        ("code", ledger_key_contract_code(deployment["wasm_hash"]), ["--wasm-hash", deployment["wasm_hash"]]),
    ]
    keys = [("TemplateList", datakey_template_list())]
    keys += [(f"Template({t['template_id']})", datakey_template(t["template_id"])) for t in deployment.get("templates", [])]
    for label, scval in keys:
        targets.append(
            (label, ledger_key_contract_data(cid, scval),
             ["--id", cid, "--key-xdr", b64(scval), "--durability", "persistent"])
        )
    return [(label, b64(key), args) for label, key, args in targets]


def rpc_get_ledger_entries(rpc_url, keys):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "getLedgerEntries", "params": {"keys": keys}}).encode()
    req = urllib.request.Request(rpc_url, body, {"Content-Type": "application/json", "User-Agent": "indexer-contract-ttl-monitor"})
    with urllib.request.urlopen(req, timeout=30) as resp:
        data = json.load(resp)
    if "error" in data:
        raise RuntimeError(f"RPC error: {data['error']}")
    return data["result"]


def evaluate(targets, result, threshold_days):
    """Return rows of (label, live_until, days_left, needs_extend). Missing entries have live_until None."""
    latest = result["latestLedger"]
    live = {e["key"]: e.get("liveUntilLedgerSeq") for e in result.get("entries") or []}
    rows = []
    for label, key, _ in targets:
        until = live.get(key)
        days = None if until is None else (until - latest) / LEDGERS_PER_DAY
        rows.append((label, until, days, days is not None and days < threshold_days))
    return rows


def render_table(rows, threshold_days):
    lines = [
        f"### Ledger entry TTLs (threshold {threshold_days} days)",
        "",
        "| entry | live_until_ledger | days remaining | action |",
        "|---|---|---|---|",
    ]
    for label, until, days, extend in rows:
        if until is None:
            lines.append(f"| {label} | missing | - | ⚠️ archived or absent (restore required) |")
        else:
            lines.append(f"| {label} | {until} | {days:.1f} | {'extend' if extend else 'ok'} |")
    return "\n".join(lines) + "\n"


def extend(args, deployment, extend_args, run=subprocess.run):
    cmd = [
        "stellar", "contract", "extend", *extend_args,
        "--ledgers-to-extend", str(int(args.extend_days * LEDGERS_PER_DAY)),
        "--source", args.source,
        "--rpc-url", deployment["rpc_url"],
        "--network-passphrase", deployment["network_passphrase"],
    ]
    print("+", " ".join(cmd), file=sys.stderr)
    if not args.dry_run:
        run(cmd, check=True)


# --- Owner rent pool (issue #351) -------------------------------------------
#
# Owners with a portfolio (DataKey::Portfolio(owner)) and an active Folder
# (DataKey::Folder(owner)) qualify for a treasury-funded TTL extension. The
# keeper discovers them from indexer data (or a supplied owner list), batches
# them into `extend_owners_ttl(Vec<Address>)` calls and reports the cost.

MAX_BATCH_SIZE = 20  # mirrors MAX_OWNER_BATCH in src/storage.rs
SC_ADDRESS_TYPE_ACCOUNT = 0
SCV_ADDRESS = 19
# Rough per-entry rent in stroops per ledger (conservative, used for reporting).
RENT_PER_LEDGER_STROOPS = 100


def scval_address(strkey):
    """Encode an account (`G...`) or contract (`C...`) strkey as an ScVal address."""
    if strkey.startswith("C"):
        return _u32(SCV_ADDRESS) + _u32(SC_ADDRESS_TYPE_CONTRACT) + decode_contract_id(strkey)
    bits = "".join(format(_B32.index(c), "05b") for c in strkey)
    raw = bytes(int(bits[i : i + 8], 2) for i in range(0, len(bits) - 7, 8))
    if len(raw) != 35 or raw[0] != 6 << 3:
        raise ValueError(f"not an account strkey: {strkey}")
    return _u32(SCV_ADDRESS) + _u32(SC_ADDRESS_TYPE_ACCOUNT) + raw[1:33]


def datakey_portfolio(owner):
    return scval_vec([scval_symbol("Portfolio"), scval_address(owner)])


def datakey_folder(owner):
    return scval_vec([scval_symbol("Folder"), scval_address(owner)])


def build_owner_targets(deployment, owners):
    """Return [(owner, portfolio_key_b64, folder_key_b64)] for the given owners."""
    cid = deployment["contract_id"]
    out = []
    for owner in owners:
        out.append((
            owner,
            b64(ledger_key_contract_data(cid, datakey_portfolio(owner))),
            b64(ledger_key_contract_data(cid, datakey_folder(owner))),
        ))
    return out


def load_owners(path):
    """Load owner addresses from a JSON file: a list of strings or {"owners": [...]}."""
    with open(path) as f:
        data = json.load(f)
    owners = data["owners"] if isinstance(data, dict) else data
    return [o for o in owners if isinstance(o, str)]


def evaluate_owners(owner_targets, result, threshold_days):
    """Return rows of (owner, days_left, needs_extend).

    An owner qualifies when both the Portfolio and Folder entries exist and the
    earliest of the two expires within `threshold_days`. Missing entries are
    reported with days_left None and are not extended.
    """
    latest = result["latestLedger"]
    live = {e["key"]: e.get("liveUntilLedgerSeq") for e in result.get("entries") or []}
    rows = []
    for owner, portfolio_key, folder_key in owner_targets:
        untils = [live.get(portfolio_key), live.get(folder_key)]
        if any(u is None for u in untils):
            rows.append((owner, None, False))
            continue
        days = (min(untils) - latest) / LEDGERS_PER_DAY
        rows.append((owner, days, days < threshold_days))
    return rows


def batch_owners(owners, batch_size=MAX_BATCH_SIZE):
    if batch_size < 1 or batch_size > MAX_BATCH_SIZE:
        raise ValueError(f"batch size must be between 1 and {MAX_BATCH_SIZE}")
    return [owners[i : i + batch_size] for i in range(0, len(owners), batch_size)]


def estimate_cost(owner_count, extend_days):
    """Return the estimated rent cost in stroops for extending `owner_count` owners."""
    ledgers = int(extend_days * LEDGERS_PER_DAY)
    return owner_count * 2 * ledgers * RENT_PER_LEDGER_STROOPS


def render_owner_table(rows, threshold_days):
    lines = [
        f"### Owner entry TTLs (threshold {threshold_days} days)",
        "",
        "| owner | days remaining | action |",
        "|---|---|---|",
    ]
    for owner, days, needs in rows:
        if days is None:
            lines.append(f"| {owner} | missing | ⚠️ not eligible (portfolio or folder absent) |")
        else:
            lines.append(f"| {owner} | {days:.1f} | {'extend' if needs else 'ok'} |")
    return "\n".join(lines) + "\n"


def extend_owners(args, deployment, owners, run=subprocess.run):
    """Invoke `extend_owners_ttl` for each batch of owners."""
    cid = deployment["contract_id"]
    for batch in batch_owners(owners, args.batch_size):
        vec = scval_vec([scval_address(o) for o in batch])
        cmd = [
            "stellar", "contract", "invoke",
            "--id", cid,
            "--fn", "extend_owners_ttl",
            "--arg-xdr", b64(vec),
            "--source", args.source,
            "--rpc-url", deployment["rpc_url"],
            "--network-passphrase", deployment["network_passphrase"],
        ]
        print("+", " ".join(cmd), file=sys.stderr)
        if not args.dry_run:
            run(cmd, check=True)


def run_owner_keeper(args, deployment, rpc, run):
    owners = load_owners(args.owners_file) if args.owners_file else []
    if not owners:
        print("no owners supplied; nothing to do")
        return 0
    owner_targets = build_owner_targets(deployment, owners)
    keys = [k for _, pk, fk in owner_targets for k in (pk, fk)]
    result = rpc(deployment["rpc_url"], keys)
    rows = evaluate_owners(owner_targets, result, args.threshold_days)
    table = render_owner_table(rows, args.threshold_days)
    print(table)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(table)

    due = [owner for owner, _, needs in rows if needs]
    cost = estimate_cost(len(due), args.extend_days)
    print(f"owners due: {len(due)}, estimated cost: {cost} stroops")
    if args.max_cost_stroops is not None and cost > args.max_cost_stroops:
        print(f"estimated cost {cost} exceeds budget cap {args.max_cost_stroops}; skipping", file=sys.stderr)
        return 2
    if due:
        extend_owners(args, deployment, due, run)
    return 0


def main(argv=None, rpc=rpc_get_ledger_entries, run=subprocess.run):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--deployment", default="deployments/testnet.json")
    p.add_argument("--threshold-days", type=float, required=True)
    p.add_argument("--extend-days", type=float, required=True)
    p.add_argument("--source", default=os.environ.get("STELLAR_ACCOUNT", "deployer"))
    p.add_argument("--dry-run", action="store_true", help="report only; print extend commands without running them")
    p.add_argument("--owners-file", help="JSON list of owner addresses to check for the rent pool")
    p.add_argument("--batch-size", type=int, default=MAX_BATCH_SIZE, help="owners per extend_owners_ttl call")
    p.add_argument("--max-cost-stroops", type=int, default=None, help="budget cap for owner extensions")
    args = p.parse_args(argv)

    with open(args.deployment) as f:
        deployment = json.load(f)

    if args.owners_file:
        return run_owner_keeper(args, deployment, rpc, run)

    targets = build_targets(deployment)
    rows = evaluate(targets, rpc(deployment["rpc_url"], [t[1] for t in targets]), args.threshold_days)

    table = render_table(rows, args.threshold_days)
    print(table)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(table)

    for (label, _, extend_args), (_, _, _, needs) in zip(targets, rows):
        if needs:
            extend(args, deployment, extend_args, run)
    return 1 if any(until is None for _, until, _, _ in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
