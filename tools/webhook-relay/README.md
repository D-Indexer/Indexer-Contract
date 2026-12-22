# Webhook relay

`relay.py` demonstrates the relay contract: events are signed with HMAC-SHA256, carry an
idempotency key `(ledger, tx, index)`, and advance a cursor only after successful delivery.
Deployments should wrap `deliver` with RPC polling, exponential retry, dead-letter logging, and a
subscription file containing topics, owner filters, URL, and secret.
