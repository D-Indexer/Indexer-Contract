# Deployment

## Prerequisites

- Rust 1.99.1 with the `wasm32v1-none` target. Both are installed automatically from
  `rust-toolchain.toml`.
- [Stellar CLI](https://github.com/stellar/stellar-cli/releases) 28.1.0
- `jq`, `python3`, `make`

## Testnet

```bash
./scripts/deploy.sh testnet
```

The script:

1. Creates the `folder-deployer` identity if it is missing and funds it via Friendbot. Override
   with `STELLAR_IDENTITY`, and set `ADMIN_IDENTITY` for a different admin.
2. Builds the optimized wasm (`make build-optimized`) and checks the template CIDs against
   `templates/manifest.json`.
3. Uploads the wasm and fails if the on-chain hash differs from the local sha256.
4. Deploys and calls `initialize`, then fails unless `get_admins()` returns exactly the admin.
5. Registers every template in `templates/manifest.json` with its metadata SHA-256 and checks
   `list_templates()`.
6. Writes `deployments/testnet.json` with the network, RPC URL, contract ID, wasm hash, admin,
   date, source commit, toolchain, tx hashes, ledgers and templates, after validating it against
   [`deployments/schema.json`](../deployments/schema.json).

Any failure stops the script with a non-zero exit code and the failing command.

### Fault handling and idempotency

RPC and Horizon calls in `scripts/deploy.sh`, `scripts/smoke-testnet.sh` and `scripts/upgrade.sh`
are written to survive the messy failures seen on real networks:

- **Ambiguous submissions.** When a transaction submission times out, or the RPC reports
  `PENDING` and later `NOT_FOUND`, the script does not blindly resubmit. It first queries
  `getTransaction` for the submitted hash (falling back to Horizon once the transaction is older
  than RPC retention) to learn whether the transaction landed. Only when it is confirmed absent is
  the transaction rebuilt and resubmitted, so `initialize` and template registration are never
  submitted twice.
- **Transient errors.** HTTP 429 (rate limit), 5xx responses and `txBAD_SEQ` are retried with
  exponential backoff. A `txBAD_SEQ` retry re-reads the account sequence number before rebuilding
  the transaction.
- **Stale ledger views.** A node whose `latestLedger` is behind the ledger of a transaction the
  script just confirmed is treated as lagging: the script waits for the node to catch up (or
  fails) instead of acting on the stale view.
- **Persistent faults.** If a fault does not clear after the retry budget, the script exits
  non-zero with a message naming the step, the transaction hash and the underlying RPC error.

These guarantees are covered by the fault-injection tests in `scripts/tests/test_deploy_sh.py`,
which drive the scripts against the mock `stellar` CLI in `scripts/tests/mock_bin/stellar`.
The mock can be scripted through environment variables to return `PENDING` then `NOT_FOUND`,
time out after submission, report a stale `latestLedger`, return HTTP 429, or fail with
`txBAD_SEQ`.

### Resuming a failed deploy

Progress is saved to `deploy-out/<network>/state.json` after every step (wasm hash, contract ID,
and the tx hash and ledger of each completed step). If a run fails, rerun with `--resume`: completed
steps are skipped, the same contract ID is reused, and only templates missing from
`list_templates()` are registered. A template that is already on-chain with a different
`metadata_uri` than the manifest stops the script. Use `--fresh` to discard the state and deploy a
new contract. Running without either flag while a state file exists is refused.

`--resume` is safe after a crash at any step. A step is recorded in `state.json` only after its
transaction is confirmed on-chain and its post-conditions (wasm hash, `get_admins`, template URIs)
have been verified, so a crash between submission and recording is resolved by the same
confirmation check described above rather than by a second submission.

### Deployment record

`deployments/<network>.json` follows [`deployments/schema.json`](../deployments/schema.json)
(JSON Schema 2020-12). CI validates every record with `python3 scripts/validate_deployments.py`.

Indexers should start `getEvents` at `deploy_ledger`, the ledger of the deploy transaction.
`ledgers` holds the ledger of each entry in `transactions`, and every template has a `ledger`.
The values come from RPC `getTransaction`, or from Horizon once the transaction is older than RPC
retention. To add them to an older record:

```bash
python3 scripts/backfill_ledgers.py backfill deployments/testnet.json
```

Then run the end-to-end check:

```bash
./scripts/smoke-testnet.sh
```

To verify that the recorded source commit reproduces the deployed contract WASM:

```bash
make verify-deployment NETWORK=testnet
```

The verifier checks the recorded Rust and Stellar CLI versions, fetches the deployed WASM, builds
`source_commit` in a temporary Git worktree, and compares both SHA-256 hashes to `wasm_hash`.
It removes the temporary worktree on success or failure. The repository history must include
`source_commit`.

## Mainnet

`./scripts/deploy.sh mainnet` uses the same flow without Friendbot, so the identity must already
exist and be funded. Complete [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) first.

### Offline or multisig signing

The mainnet admin should be a multisig or hardware-backed account whose keys never touch the
deploy machine. With `ADMIN_ADDRESS` set to that account (it is also the source of every
transaction), the deploy runs one step at a time: `upload_wasm`, `deploy`, `initialize`, then
`template-<id>` for each manifest entry.

```bash
export ADMIN_ADDRESS=G...
./scripts/deploy.sh mainnet --build-only        # writes deploy-out/mainnet/<step>.xdr and <step>.txt
stellar tx sign --sign-with-key <signer> --network mainnet < deploy-out/mainnet/<step>.xdr > signed.xdr
./scripts/deploy.sh mainnet --submit signed.xdr # submits, verifies and records the step
# repeat --build-only / sign / --submit until the script writes deployments/mainnet.json
```

Each step is built only after the previous one is on-chain, so its sequence number is current
when it is signed. `<step>.txt` lists the operation, arguments and fee for signers. The deploy
step uses a random salt, so the contract ID is known when the XDR is built. After each submit the
script runs the same checks as a local deploy: the on-chain wasm hash, `get_admins` and the
template URIs, then `list_templates` after the last template.

## Upgrades

Contract code is upgraded in place, but never in a single transaction. An upgrade goes through
the same admin timelock queue as admin set changes, with a longer delay
(`UPGRADE_TIMELOCK_LEDGERS`, 3 days). The direct `upgrade` entry point has been removed, so the
only way to change the code is:

1. **Upload the wasm first.** `queue_admin_change` does not check that the hash is already
   uploaded (the host rejects an unknown hash at execute time), so upload before queueing:

   ```bash
   stellar contract upload --wasm target/wasm32v1-none/release/<contract>.wasm --network testnet
   ```

2. **Queue the upgrade.** `queue_admin_change` with `AdminOp::Upgrade(<wasm hash>)`. This emits
   `adm_q` with the wasm hash, so monitors and users can fetch the wasm and verify it with
   `make verify-deployment` before it goes live. The queued change can be cancelled with
   `cancel_admin_change`.
3. **Wait for the ETA.** Executing before the ETA fails.
4. **Execute.** `execute_admin_change` calls `update_current_contract_wasm` and emits `upgraded`
   with `[old_version, new_wasm_hash]`.

`./scripts/upgrade.sh <network> <wasm>` runs these steps, waiting for the ETA between queueing
and executing:

```bash
./scripts/upgrade.sh testnet target/wasm32v1-none/release/<contract>.wasm
```

The script uploads the wasm, queues `AdminOp::Upgrade`, polls until the ETA ledger is reached,
then executes the change and prints the new wasm hash. Use `--queue-only` to stop after queueing
(for example to inspect the wasm before executing), and `--cancel` to cancel a pending upgrade.

If you need to move to a different contract instead, deploy a new contract, then update
`CONTRACT_ID` in `Indexer-Frontend` and `Indexer-Backend` and re-index from the new contract.

## Migrating to a new contract ID

An in-place upgrade cannot change the storage layout or split a contract. When that is needed, the
new version is deployed at a new contract ID and existing Folders and portfolios are moved with the
export/import tooling below. The move is verifiable: the old contract is snapshotted into a
canonical JSONL file with a Merkle root, the new contract records that root while importing, and a
verification script re-reads the new contract and compares it with the snapshot.

### 1. Export the old contract

`tools/state-export` enumerates owners (from the indexer or from the event replay), reads every
ledger entry through `getLedgerEntries`, and writes a canonical JSONL snapshot plus a Merkle root:

```bash
cargo run --release --manifest-path tools/state-export/Cargo.toml -- \
  --network testnet \
  --contract-id <OLD_CONTRACT_ID> \
  --owners-from-indexer <INDEXER_URL> \
  --out snapshots/testnet-<OLD_CONTRACT_ID>.jsonl
```

The command prints the snapshot root and writes it next to the snapshot as
`<snapshot>.root`. Keep both files: the root is what the new contract records, and the snapshot is
what the verifier compares against. The snapshot is canonical (records sorted by key, one JSON
object per line), so re-running the export against the same ledger state produces the same root.

### 2. Deploy a fresh contract

Deploy the new wasm as usual (`./scripts/deploy.sh <network>` or the offline flow above). Do not
register templates or call any user-facing entry point yet: the contract must stay in its
`Importing` phase until the import is finished.

### 3. Enter the Importing phase

The new contract starts in a phase that only accepts admin imports. `import_batch` is admin-only
and is rejected outside the `Importing` phase, so no user can claim a name or mint while the
snapshot is being loaded.

### 4. Import the snapshot

`import_batch(Vec<ImportRecord>)` writes records directly, without fees and without emitting any
event other than `imported`. It also records the snapshot root on the contract. Split the snapshot
into batches small enough to fit a transaction (the tool does this automatically):

```bash
cargo run --release --manifest-path tools/state-export/Cargo.toml -- import \
  --network testnet \
  --contract-id <NEW_CONTRACT_ID> \
  --snapshot snapshots/testnet-<OLD_CONTRACT_ID>.jsonl \
  --root "$(cat snapshots/testnet-<OLD_CONTRACT_ID>.jsonl.root)"
```

Each batch emits one `imported` event carrying the batch index and the number of records written.
Re-running a batch that was already applied is a no-op, so an interrupted import can be resumed by
running the same command again.

### 5. Finish the import

Once every batch is on-chain, call `finish_import()` as the admin. It checks that the recorded
root matches the root passed to the import and moves the contract out of the `Importing` phase.

**Import is permanently disabled after `finish_import()`.** There is no entry point that re-enters
the `Importing` phase, and `import_batch` fails with an error once the phase has moved on. This is
an invariant covered by a test: after `finish_import()`, every `import_batch` call is rejected for
the lifetime of the contract, including after an in-place upgrade.

### 6. Verify

Re-read the new contract and compare it with the snapshot:

```bash
cargo run --release --manifest-path tools/state-export/Cargo.toml -- verify \
  --network testnet \
  --contract-id <NEW_CONTRACT_ID> \
  --snapshot snapshots/testnet-<OLD_CONTRACT_ID>.jsonl
```

The verifier recomputes the Merkle root from the snapshot, reads the root recorded on the new
contract, and compares every entry in the snapshot with the live state. It exits non-zero on any
missing, extra or differing record. Only after it passes should `CONTRACT_ID` be updated in
`Indexer-Frontend` and `Indexer-Backend` and indexing restarted from the new contract's
`deploy_ledger`.

### Local-network end-to-end check

The whole flow is exercised on a local network:

```bash
make dev                                   # seed a local network with Folders and portfolios
# export from the seeded contract, deploy a fresh contract, import, finish, verify
```

The test seeds state with `make dev`, exports it, deploys a fresh contract, imports the snapshot,
calls `finish_import()`, and runs the verifier against the new contract. It also asserts that
`import_batch` is rejected after `finish_import()`.

## Reproducible build (Docker)

`make verify-deployment` assumes that rebuilding the source with the pinned toolchain reproduces
the deployed wasm hash. That only holds if every input to the build is deterministic: the
toolchain, the host target, the build paths and the optimizer.

### Supported environments

The optimized wasm is expected to be byte-identical across all of these:

| Environment | How it is built | Notes |
| --- | --- | --- |
| Ubuntu x86_64 (GitHub `ubuntu-latest`) | `make build-optimized` | Native build, `wasm32v1-none` target |
| Ubuntu arm64 (GitHub `ubuntu-24.04-arm`) | `make build-optimized` | Native build, `wasm32v1-none` target |
| Docker image (`Dockerfile`) | `make docker-build` | Pinned `linux/amd64` base image by digest, fixed paths, non-root user |
| macOS developer machine | `make build-optimized` | Apple Silicon runs the Docker image under emulation |

Anything else (a different Rust or Stellar CLI version, a different `wasm-opt`, a host without the
pinned target, or a build outside the repository root with an unpinned path) is unsupported and may
produce a different hash.

### Pinned toolchain requirements

- Rust and the `wasm32v1-none` target exactly as pinned in `rust-toolchain.toml` (installed
  automatically by `rustup`).
- Stellar CLI 28.1.0, as recorded in `deployments/<network>.json` and checked by
  `make verify-deployment`.
- `wasm-opt` from the version pinned by the build (the Docker image installs it by checksum).
- The release profile strips symbols, and SEP-0055 metadata must contain no timestamp or local
  path. Do not add build scripts, `env!`-style path captures or `--remap-path-prefix` overrides that
  reintroduce them.

### Verifying hashes across hosts

CI runs a matrix job (`.github/workflows/release.yml`) that builds the optimized wasm on Ubuntu
x86_64, Ubuntu arm64 and in the Docker image, each from a different checkout path, and compares the
sha256 of every artifact. On a mismatch the job fails and uploads both wasms plus a
`wasm-objdump`/`diffoscope` diff as artifacts.

To check locally against a deployed contract:

```bash
make build-optimized
sha256sum target/wasm32v1-none/release/<contract>.wasm
make docker-build
make verify-deployment NETWORK=testnet
```

`make docker-build` builds the optimized wasm inside the pinned `linux/amd64` image from the
`Dockerfile` (base image by digest, rustup and Stellar CLI checksum-verified, non-root user, fixed
paths) and prints its sha256. Apple Silicon runs the same image under emulation. `.devcontainer/`
opens the `dev` stage of the same image.

Expected hash: at `8fc9510` both `make docker-build` and the native `make build-optimized` produced
`b262c3163359fb81adb20f0c6d6623579a5df02ee6221f4bf31d76487fb32055` on x86_64 Linux. The current
`main` does not compile (see the PR description), so its hash will be recorded once that is fixed.
