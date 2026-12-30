# Replay

Reference event replayer for the indexer. It reads recorded event JSON, folds
it into contract state using the same rules as the contract, and can diff that
state against a live state snapshot or Soroban RPC reads.

The replayer is the executable specification of how events are folded into
state. If the backend and the replayer disagree, one of them is wrong.

## Library API

The crate is a library (`replay`) as well as a binary. The library entry point
is the state fold:

```rust
use replay::{fold, try_fold, Event, State};

let state: State = fold(&events); // panics on an unknown or malformed event
let state: Result<State, String> = try_fold(&events);
```

- `fold(events: &[Event]) -> State` sorts events by ledger and applies them.
- `try_fold(events: &[Event]) -> Result<State, String>` is the same fold with
  explicit error reporting.
- `State::replay(events)` is the method behind `try_fold`; `State::apply(event)`
  applies a single event.
- `diff(&rebuilt, &live) -> Vec<Diff>` compares two `State` values field by
  field.
- `decode::{decode_events, parse_json}` decode the recorder JSON format in
  `Event`s.
- `live::parse_live_state` parses a live state snapshot.

`State` tracks admins, folder/owner mappings, templates, user template
selection and usage, portfolios, lease config, price tiers, update interval,
guardians, pending commitments, recoveries, revocations, text records, payment
addresses, lease expiries and non-visible portfolio moderation statuses.

The contract property test in `src/replay_property.rs` generates a scripted
flow plus random operations, converts the emitted XDR events into `Event`s,
runs `replay::try_fold`, and compares the result with a `State` built from
contract storage reads after every successful call.

## Building and running

```sh
cargo run -p replay -- --events fixtures/events.json
```

Run the crate tests with:

```sh
cargo test -p replay --locked
```

## CLI

```
usage: replay --events <FILE|-> [--live <FILE>] [--contract <ID>] [--rpc-url <URL>]

  --events    recorded events JSON (one object per line or an array), '-' for stdin
  --live      live state snapshot JSON; omit to skip the diff
  --contract  contract ID to read live state from (requires --rpc-url)
  --rpc-url   Soroban RPC endpoint, e.g. https://soroban-testnet.stellar.org

exit codes: 0 no diffs, 1 diffs found, 2 usage or input error
```

### `--events <PATH>`

Reads recorded events from disk (or stdin with `-`). The input may be a JSON
array of event objects or newline-delimited JSON objects. Each event has a
numeric `ledger`, a topic under `prefix_topics[0]` (or the legacy `topic`
string), and a `params` object holding its data fields in declaration order:

```json
{"ledger":102,"prefix_topics":["folder_cl"],"params":{"owner":"GOWNER","folder_name":"alice.folder","fee_paid":"0","expiry":"none"}}
```

`expiry` is `"none"` or an empty string for a permanent claim, otherwise the
lease expiry timestamp in seconds. `tiers_set` encodes tiers as
`"max_len=amount,..."` and `guard_set` encodes guardians as comma-separated
addresses, matching the format consumed by `State::apply`.

### `--live <PATH>`

Parses a live state snapshot and diffs it against the folded state:

```json
{
  "admins": ["GADMIN"],
  "identities": [{"owner": "GOWNER", "folder_name": "alice.folder"}],
  "templates": [{"template_id": 1, "metadata_uri": "ipfs://meta", "creator": "GCREATOR"}],
  "portfolios": [{"owner": "GOWNER", "template_id": 1, "ipfs_cid": "bafy"}]
}
```

### `--contract <ID>` / `--rpc-url <URL>`

The CLI accepts these flags for RPC-backed live reads, but this build does not
wire up the RPC calls; use `--live <snapshot.json>` or the contract property
test instead. `--contract` without `--rpc-url` is reported as a usage error.

## Exit codes

| Code | Meaning |
| ---- | ------- |
| `0`  | Success: events folded, and live state matched when diffing was requested. |
| `1`  | Runtime failure: unreadable input, malformed JSON, decode/fold error, or diffs found. |
| `2`  | Usage error: missing or conflicting flags, or an unknown argument. |

Errors are written to stderr; the summary and diff output are written to stdout.

## Event topics

The replayer decodes every event topic documented in
[`docs/EVENTS.md`](../../docs/EVENTS.md). Each topic has a decode fixture in
`tools/replay/src/decode.rs`. When a new topic is added to `docs/EVENTS.md`,
add a matching decode test here in the same change.

## Property-test seeds

The contract replay property test runs with a fixed seed by default so CI is
deterministic. Override it with:

```sh
REPLAY_PROP_SEED=42 REPLAY_PROP_STEPS=150 cargo test -p indexer-contract --lib replay_property --locked
```

`REPLAY_PROP_SEED` accepts decimal or `0x`-prefixed hex. The scheduled
`Replay property` workflow runs fixed-seed coverage on pull requests and random
seeds nightly.

## Related

- [`docs/EVENTS.md`](../../docs/EVENTS.md) — event topic reference.
- [`scripts/backfill_ledgers.py`](../../scripts/backfill_ledgers.py) — Python consumer of the same event data.
- [`docs/testnet-smoke-run.md`](../../docs/testnet-smoke-run.md) — source of the recorded fixtures.
