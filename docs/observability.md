# Contract observability quickstart

The exporter is intentionally separate from the contract and does not write
ledger state. It polls Soroban RPC and exposes Prometheus metrics. Start the
local stack from the repository root:

```sh
CONTRACT_ID=C... docker compose -f ops/docker-compose.observability.yml up
```

Prometheus is available at `http://localhost:9090`, Grafana at
`http://localhost:3000`, and raw metrics at `http://localhost:9108/metrics`.
Set `SOROBAN_RPC_URL` for a network other than testnet. For an offline smoke
check, point `EXPORTER_FIXTURE` at `tools/exporter/fixtures/sample.json` and
run the exporter directly.

The TTL alert assumes Stellar's approximately five-second ledger close time;
the dashboard should be tuned if the network's operating characteristics or
the contract's persistent TTL policy changes. RPC outages leave the last good
sample visible and are logged for operator action.
