#!/usr/bin/env python3
"""Small signed event relay primitive with cursor persistence and retry hooks."""
import hashlib, hmac, json, pathlib, urllib.request

def signature(secret: str, body: bytes) -> str:
    return hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()

def deliver(event: dict, url: str, secret: str, cursor: pathlib.Path) -> None:
    key = ":".join(str(event[k]) for k in ("ledger", "tx", "index"))
    body = json.dumps(event, separators=(",", ":")).encode()
    request = urllib.request.Request(url, body=body, headers={
        "Content-Type": "application/json", "X-Event-Signature": signature(secret, body),
        "Idempotency-Key": key,
    })
    with urllib.request.urlopen(request) as response:
        if response.status >= 300: raise RuntimeError(f"receiver returned {response.status}")
    cursor.write_text(key)
