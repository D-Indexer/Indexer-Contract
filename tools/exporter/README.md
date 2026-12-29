# Folder contract metrics exporter

`exporter.py` polls the configured Soroban RPC and exposes Prometheus text on
`/metrics` (port `9108` by default) and a liveness endpoint on `/healthz`.
Metrics include claims, mint failures and error codes, fee revenue, minimum
TTL headroom, pending admin changes, active recoveries, and treasury
reconciliation status.

For deterministic offline development, set `EXPORTER_FIXTURE` to a recorded
JSON snapshot (see `fixtures/sample.json`). The fixture shape is also the
normalization boundary used by the parser tests. RPC failures keep the last
good sample and are logged; they do not make the HTTP endpoint disappear.

```sh
EXPORTER_FIXTURE=tools/exporter/fixtures/sample.json python3 tools/exporter/exporter.py
curl http://127.0.0.1:9108/metrics
```
