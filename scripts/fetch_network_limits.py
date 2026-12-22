#!/usr/bin/env python3
"""Fetch Soroban ConfigSetting entries into reviewable network-limit fixtures."""
import argparse, json, pathlib, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--network", choices=("testnet", "mainnet"), required=True)
    p.add_argument("--rpc", required=True, help="Soroban RPC JSON endpoint")
    p.add_argument("--out", default=None)
    args = p.parse_args()
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "getLedgerEntries", "params": {"keys": []}}).encode()
    req = urllib.request.Request(args.rpc, body, {"Content-Type": "application/json"})
    with urllib.request.urlopen(req) as response:
        payload = json.load(response)
    out = pathlib.Path(args.out) if args.out else ROOT / "tests" / "fixtures" / "network_limits" / f"{args.network}.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps({"network": args.network, "source": args.rpc, "entries": payload.get("result", {}).get("entries", [])}, indent=2) + "\n")
    print(f"wrote {out}")

if __name__ == "__main__":
    main()
