# Replay

Reference event replayer for the indexer. It reads recorded Soroban `getEvents` responses, folds them into contract state using the same rules as the backend, and can diff that state against a live RPC node or a previously captured state snapshot.

The replayer is the executable specification of how events are folded into state. If the backend and the replayer disagree, one of them is wrong.

## Building and running

```sh
cargo run -p replay -- --events fixtures/events.json
```

The crate is a workspace member and is built and tested in CI (`cargo test -p replay`).

## CLI

```
replay [OPTIONS]

Options:
  --events <PATH>     Path to a recorded getEvents JSON file (required unless --live is used)
  --live              Fetch events from a live RPC node instead of a file
  --contract <ID>     Contract ID to filter events by (required with --live)
  --rpc-url <URL>     Soroban RPC endpoint (required with --live; defaults to $SOROBAN_RPC_URL)
  -h, --help          Print help
```

### `--events <PATH>`

Reads a recorded `getEvents` response from disk. The file may be either:

- a single JSON object, as returned by `getEvents`, or
- a JSON array of such objects (one per ledger range / page), or
- newline-delimited JSON (NDJSON), one `getEvents` object per line.

All three forms are accepted and concatenated in file order. Events are sorted by `(ledger, txIndex, eventIndex)` before folding, so out-of-order pages are handled.

Example (single object):

```json
{
  "events": [
    {
      "type": "contract",
      "ledger": 1234,
      "ledgerClosedAt": "2025-01-01T00:00:00Z",
      "contractId": "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
      "id": "0000000001-0000000000",
      "pagingToken": "0000000001-0000000000",
      "inSuccessfulContractCall": true,
      "topic": ["AAAADwAAAAh0cmFuc2Zlcg=="],
      "value": "AAAAAQAAAAA="
    }
  ],
  "latestLedger": 1234
}
```

Example (NDJSON):

```
{"events":[...],"latestLedger":1234}
{"events":[...],"latestLedger":1235}
```

### `--live`

Fetches events from a Soroban RPC node using `getEvents`, paging from the contract's start ledger up to `latestLedger`. Requires `--contract` and `--rpc-url` (or `SOROBAN_RPC_URL`).

The `live` feature must be enabled at build time:

```sh
cargo run -p replay --features live -- --live --contract C... --rpc-url https://rpc.example
```

### `--contract <ID>`

Filters events to a single contract ID. Required with `--live`; optional with `--events` (when omitted, all contract events in the file are folded).

### `--rpc-url <URL>`

Soroban RPC endpoint used by `--live`. Falls back to the `SOROBAN_RPC_URL` environment variable.

## Live-state JSON shape

The replayer emits a single JSON document on stdout describing the folded state:

```json
{
  "contract": "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
  "latestLedger": 1234,
  "eventCount": 42,
  "state": {
    "balances": {
      "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF": "1000"
    },
    "records": {
      "1": {
        "owner": "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        "amount": "500",
        "status": "active"
      }
    },
    "recovered": [],
    "revoked": []
  }
}
```

Field notes:

- `contract` — the contract ID the state was folded for, or `null` when `--contract` was not given.
- `latestLedger` — the highest `latestLedger` seen in the input, or the RPC's `latestLedger` for `--live`.
- `eventCount` — number of events folded.
- `state` — the folded state. Keys are stable and sorted; numeric values are encoded as decimal strings to avoid precision loss.
  - `balances` — map of account address to balance.
  - `records` — map of record ID to record object.
  - `recovered` — list of recovered record IDs, in fold order.
  - `revoked` — list of revoked record IDs, in fold order.

The output is deterministic: the same input always produces byte-identical JSON, which makes it suitable for golden-file tests and for diffing against a live node.

## Exit codes

| Code | Meaning |
| ---- | ------- |
| `0`  | Success. Events were decoded and folded without error. |
| `1`  | Runtime failure: unreadable input file, malformed JSON, RPC error, or a decode error on an event. |
| `2`  | Usage error: missing or conflicting flags (for example `--live` without `--contract`), or an unknown argument. |

Errors are written to stderr; the state JSON is written to stdout only on success.

## Event topics

The replayer decodes every event topic documented in [`docs/EVENTS.md`](../../docs/EVENTS.md). Each topic has a decode test in `tools/replay/src/decode.rs`. When a new topic is added to `docs/EVENTS.md`, add a matching decode test here in the same change.

## Fixtures

Recorded `getEvents` responses live in `tools/replay/fixtures/`. Each fixture is paired with an expected state JSON (`*.expected.json`) and exercised by `cargo test -p replay`. See `docs/testnet-smoke-run.md` for how the recordings were captured.

## Related

- [`docs/EVENTS.md`](../../docs/EVENTS.md) — event topic reference.
- [`scripts/backfill_ledgers.py`](../../scripts/backfill_ledgers.py) — Python consumer of the same event data.
- [`docs/testnet-smoke-run.md`](../../docs/testnet-smoke-run.md) — source of the recorded fixtures.