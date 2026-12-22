#!/usr/bin/env python3
"""Print a concise semantic diff for Soroban test snapshots."""
import argparse, json
from pathlib import Path

VOLATILE = {"nonce", "ledger_sequence", "ttl", "sequence", "timestamp"}

def normalise(value):
    if isinstance(value, dict):
        return {k: normalise(v) for k, v in value.items() if k not in VOLATILE}
    if isinstance(value, list):
        return [normalise(v) for v in value]
    return value

def load(path):
    return normalise(json.loads(path.read_text()))

def main():
    p = argparse.ArgumentParser()
    p.add_argument("before", type=Path); p.add_argument("after", type=Path)
    args = p.parse_args()
    before, after = load(args.before), load(args.after)
    if before == after:
        print("No semantic snapshot changes.")
        return
    print(f"## {args.after.name}")
    for section in ("auth", "events", "storage"):
        if before.get(section) != after.get(section):
            print(f"- {section} changed")
    for key in sorted(set(before) | set(after)) - {"auth", "events", "storage"}:
        if before.get(key) != after.get(key): print(f"- {key} changed")

if __name__ == "__main__":
    main()
