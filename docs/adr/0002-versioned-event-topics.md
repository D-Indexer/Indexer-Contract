# ADR 0002: versioned event topics

## Decision

New indexer events use the namespace `folder`, version `v1`, and an action symbol as their
first three topics: `["folder", "v1", "claim"]`, followed by indexed values. The event payload
remains positional and may only append fields. During migration producers may emit the legacy
single-symbol topic and the namespaced topic together; consumers must accept both forms.

The dual-emission window is controlled by the `INDEXER_EVENT_COMPAT` deployment flag and is
disabled after one release window. Schema and replay tooling expose the topic form so indexers
can route without guessing.
