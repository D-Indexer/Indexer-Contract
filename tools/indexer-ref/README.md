# Reference indexer model

This directory is the canonical relational projection of the event decoder. Apply migrations in
order, decode each RPC page with `tools/replay`, and insert the page in one transaction. The
`event_log` primary key makes re-ingestion idempotent; update `indexer_cursor` only after the
transaction commits.
