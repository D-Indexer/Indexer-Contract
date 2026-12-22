#!/usr/bin/env python3
"""Small, fixture-friendly Prometheus exporter for Folder contract health.

The collector deliberately accepts normalized RPC responses as JSON so the
same parsing code can be exercised with recorded fixtures.  Set
EXPORTER_FIXTURE to a JSON file for an offline run; otherwise the poller uses
Soroban JSON-RPC methods and exposes the last successful sample.
"""
from __future__ import annotations

import json
import os
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

RPC_URL = os.getenv("SOROBAN_RPC_URL", "https://soroban-testnet.stellar.org")
CONTRACT_ID = os.getenv("CONTRACT_ID", "")
POLL_SECONDS = float(os.getenv("EXPORTER_POLL_SECONDS", "30"))


def _number(value: Any, default: float = 0) -> float:
    try:
        return float(value)
    except (TypeError, ValueError):
        return default


def _topic(event: dict[str, Any]) -> str:
    topics = event.get("topics", event.get("topic", []))
    if isinstance(topics, list):
        return ":".join(str(item).lower() for item in topics)
    return str(topics).lower()


def collect_metrics(snapshot: dict[str, Any]) -> dict[str, float | dict[str, float]]:
    """Convert a normalized RPC snapshot into stable metric values."""
    events = snapshot.get("events") or []
    transactions = snapshot.get("transactions") or []
    entries = snapshot.get("entries") or snapshot.get("ledger_entries") or []
    claims = sum("claim" in _topic(event) for event in events)
    mints = sum("mint" in _topic(event) for event in events)
    recoveries = sum("recover" in _topic(event) for event in events)
    fee_revenue = sum(_number(event.get("fee", event.get("fee_revenue"))) for event in events)

    failures: dict[str, float] = {}
    for tx in transactions:
        result = str(tx.get("status", tx.get("result", tx.get("successful", "success")))).lower()
        if result in {"success", "successful", "true", "successfully"}:
            continue
        code = str(tx.get("error_code", tx.get("result_code", "unknown")))
        failures[code] = failures.get(code, 0) + 1

    current = _number(snapshot.get("current_ledger", snapshot.get("ledger", 0)))
    ttl_values = []
    for entry in entries:
        until = entry.get("liveUntilLedgerSeq", entry.get("live_until_ledger_seq"))
        if until is not None:
            ttl_values.append(max(0, _number(until) - current))
    pending = _number(snapshot.get("pending_admin_operations"), sum("adm_q" in _topic(e) for e in events))
    active_recoveries = _number(snapshot.get("active_recoveries"), recoveries)
    mismatch = 1 if snapshot.get("treasury_reconciliation_mismatch", False) else 0
    return {
        "indexer_claims_total": claims,
        "indexer_mints_total": mints,
        "indexer_mint_failures_total": sum(failures.values()),
        "indexer_fee_revenue_total": fee_revenue,
        "indexer_ttl_headroom_ledgers": min(ttl_values) if ttl_values else 0,
        "indexer_pending_admin_operations": pending,
        "indexer_recoveries_active": active_recoveries,
        "indexer_treasury_reconciliation_mismatch": mismatch,
        "indexer_transaction_failures_total": failures,
    }


def render_metrics(metrics: dict[str, Any]) -> str:
    lines = ["# HELP indexer_claims_total Successful claim events observed.",
             "# TYPE indexer_claims_total counter"]
    for name, value in metrics.items():
        if isinstance(value, dict):
            lines.append(f"# TYPE {name} counter")
            for label, count in value.items():
                safe = label.replace('\\', '\\\\').replace('"', '\\"')
                lines.append(f'{name}{{error_code="{safe}"}} {count:g}')
        else:
            kind = "counter" if name.endswith("_total") else "gauge"
            lines.append(f"# TYPE {name} {kind}")
            lines.append(f"{name} {float(value):g}")
    return "\n".join(lines) + "\n"


def rpc_call(method: str, params: dict[str, Any]) -> Any:
    request = urllib.request.Request(
        RPC_URL,
        data=json.dumps({"jsonrpc": "2.0", "id": method, "method": method, "params": params}).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=10) as response:  # nosec B310: configured RPC URL
        body = json.load(response)
    if body.get("error"):
        raise RuntimeError(body["error"])
    return body.get("result", {})


def fetch_snapshot() -> dict[str, Any]:
    fixture = os.getenv("EXPORTER_FIXTURE")
    if fixture:
        with open(fixture, encoding="utf-8") as stream:
            return json.load(stream)
    events = rpc_call("getEvents", {"filters": [{"type": "contract", "contractIds": [CONTRACT_ID]}]})
    entries = rpc_call("getLedgerEntries", {"keys": []})
    transactions = rpc_call("getTransactions", {"limit": 100})
    return {
        "events": events.get("events", events if isinstance(events, list) else []),
        "entries": entries.get("entries", entries if isinstance(entries, list) else []),
        "transactions": transactions.get("transactions", transactions if isinstance(transactions, list) else []),
        "current_ledger": entries.get("latestLedger", 0),
    }


class MetricsHandler(BaseHTTPRequestHandler):
    metrics: str = ""
    def do_GET(self) -> None:  # noqa: N802
        if self.path == "/healthz":
            self.send_response(200); self.end_headers(); self.wfile.write(b"ok\n"); return
        if self.path != "/metrics":
            self.send_response(404); self.end_headers(); return
        body = self.metrics.encode()
        self.send_response(200); self.send_header("Content-Type", "text/plain; version=0.0.4"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *_args: Any) -> None:
        return


def serve() -> None:
    state: dict[str, str] = {"metrics": ""}
    def poll() -> None:
        while True:
            try:
                state["metrics"] = render_metrics(collect_metrics(fetch_snapshot()))
            except Exception as exc:  # keep serving the last good sample
                print(f"exporter poll failed: {exc}", flush=True)
            time.sleep(POLL_SECONDS)
    class Handler(MetricsHandler):
        pass
    Handler.metrics = state["metrics"]
    def handler_metrics() -> None:
        Handler.metrics = state["metrics"]
    threading.Thread(target=lambda: (poll()), daemon=True).start()
    server = ThreadingHTTPServer((os.getenv("EXPORTER_BIND", "0.0.0.0"), int(os.getenv("EXPORTER_PORT", "9108"))), Handler)
    while True:
        handler_metrics(); server.handle_request()


if __name__ == "__main__":
    serve()
