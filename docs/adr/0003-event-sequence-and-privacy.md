# ADR 0003: event sequence and privacy guidance

Event payloads are append-only and permanently public. New sensitive values should be represented
by a digest or count, while current values remain available through authenticated getters. Event
consumers should persist the ledger/transaction/event tuple as an idempotency key and use the
appended sequence field where supplied to detect gaps.
