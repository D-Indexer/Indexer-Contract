# Indexer-Contract

[![Soroban Contract CI](https://github.com/D-Indexer/Indexer-Contract/actions/workflows/contract-ci.yml/badge.svg)](https://github.com/D-Indexer/Indexer-Contract/actions/workflows/contract-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

The Soroban smart contract (Rust, `soroban-sdk` 29.0.1) behind **Folder**, a decentralized
portfolio tool on Stellar. A user claims a unique `name.folder` handle tied to their Stellar
address, picks one of the admin-registered portfolio templates, and anchors their portfolio on-chain
as a record that links owner, template and the IPFS CID of the portfolio content. Anyone can look up
a Folder name or verify that an address holds a portfolio. Every state change emits a typed event
that the Folder backend indexes. The frontend
([`Indexer-Frontend`](https://github.com/D-Indexer/Indexer-Frontend)) and backend
([`Indexer-Backend`](https://github.com/D-Indexer/Indexer-Backend)) live in separate repositories.

## Testnet deployment

| | |
|---|---|
| Contract ID | [`CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV`](https://stellar.expert/explorer/testnet/contract/CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV) |
| Wasm hash | `83fa464a26a7827a4b2a2b8d23f5a28d8c62a0536c0f373f42c76631ade2396b` |
| Network / RPC | `testnet` / `https://soroban-testnet.stellar.org` |
| Admin | [`GCFADTAQ…TD2RXMBZ`](https://stellar.expert/explorer/testnet/account/GCFADTAQUXYFXUW7G65YXIQTTDORMT72FFTUYFEEUXJZDNAYTD2RXMBZ) |
| Templates | `1`, `2`, `3` ([`templates/`](templates/)) |
| Deployed | 2026-11-09 |

The full record, including transaction hashes, is in
[`deployments/testnet.json`](deployments/testnet.json). The wasm hash can be reproduced with
`make wasm-hash` at the current commit. An end-to-end run against this contract (claim → mint →
update → verify, with tx links) is in [`docs/testnet-smoke-run.md`](docs/testnet-smoke-run.md).

## Status

| Area | Status | Notes |
|---|---|---|
| Folder name claim and lookup (both directions) | ✅ | One name per address, one address per name |
| Template registry (register, get, list) | ✅ | Admin-only, at most 256 templates, metadata must be `ipfs://` |
| Template metadata, categories and schema compatibility | ✅ | `TemplateMeta { category, tags, min_schema, max_schema }` stored under its own key; `list_templates_by_category` uses a bounded per-category index; mint and switch enforce the schema range |
| Template selection per user | ✅ | Kept in sync with the minted portfolio |
| Portfolio mint / update / read | ✅ | One portfolio per address |
| Contract preflights (`can_claim`, `can_mint`, `can_update`) | ✅ | Read-only advisory checks; no auth or writes |
| `verify_portfolio` | 🟡 | Returns whether the address has a portfolio. It does not check the content behind the CID. Returns `false` for a portfolio whose status is `Hidden` (see [Portfolio status](#portfolio-status)). |
| Input validation (names, CIDs, URIs, IDs) | ✅ | Checks shape only, see [docs/VALIDATION.md](docs/VALIDATION.md) |
| Admin management | ✅ | Add/remove with a 10-admin cap and last-admin protection, timelocked (~24h) via `queue_admin_change` / `execute_admin_change`. M-of-N approvals: `admin_quorum` (default 1) must approve before execution; the proposer counts as the first approval. |
| Events for every state change | 🟡 | All writes emit events. There is no schema version field yet ([#137](https://github.com/D-Indexer/Indexer-Contract/issues/137)). |
| Storage TTL extension | ✅ | Instance and persistent entries extended to 120 days, see [docs/STORAGE.md](docs/STORAGE.md) |
| Testnet deployment + smoke test | ✅ | Scripted, recorded, and re-runnable from CI |
| CI (fmt, clippy, tests, optimized wasm) | ✅ | On every PR; the wasm is uploaded as an artifact |
| Initialization in the deploy transaction (constructor) | ⬜ | `initialize` is a separate call; the deploy script verifies the admin afterwards ([#138](https://github.com/D-Indexer/Indexer-Contract/issues/138)) |
| Template versioning / deprecation | ⬜ | Registered templates can't be changed or retired ([#139](https://github.com/D-Indexer/Indexer-Contract/issues/139)) |
| Folder name release or transfer | ⬜ | Names are permanent ([#141](https://github.com/D-Indexer/Indexer-Contract/issues/141)) |
| Portfolio transfer | ⬜ | Portfolios are bound to the minting address; this is not a transferable token standard ([#141](https://github.com/D-Indexer/Indexer-Contract/issues/141)) |
| Contract upgrade entry point | ✅ | Timelocked (~3 days) via `AdminOp::Upgrade(wasm_hash)`; the queued hash is emitted in `adm_q` |
| State export / import for contract-ID migration | ✅ | `tools/state-export` writes a canonical JSONL snapshot plus a Merkle root; the new deployment imports it during an `Importing` phase (`import_batch`, `finish_import`) and then permanently disables import. See [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md). |
| Fuzz / property tests | ⬜ | Validation is covered by example-based unit tests only ([#136](https://github.com/D-Indexer/Indexer-Contract/issues/136)) |
| Adversarial fee-token coverage | ✅ | EvilToken + SAC deauthorisation/clawback tests on every money path; tracked treasury accounting caps withdrawals against lying balances (see [docs/SECURITY.md](docs/SECURITY.md#fee-token-policy)) |
| Mainnet deployment | ⬜ | See [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) and [#127](https://github.com/D-Indexer/Indexer-Contract/issues/127) |

## Quick start

Prerequisites: [rustup](https://rustup.rs) (the toolchain pinned in
[`rust-toolchain.toml`](rust-toolchain.toml), Rust 1.99.1 with `wasm32v1-none`, installs on first
use), [Stellar CLI](https://github.com/stellar/stellar-cli/releases) 28.1.0, `jq`, `python3`.

```bash
# Build
make build-optimized      # stellar contract build --optimize -> target/stellar/indexer_contract.wasm
make wasm-hash            # sha256 = the on-chain wasm hash

# Test
make test                 # cargo test (unit tests + previous-release upgrade harness)
make check                # fmt-check, cargo check, clippy -D warnings, tests, wasm build, script syntax

# Deploy to testnet (creates and Friendbot-funds the `folder-deployer` identity if needed,
# initializes, registers templates/manifest.json, writes deployments/testnet.json)
./scripts/deploy.sh testnet

# End-to-end check against deployments/testnet.json
./scripts/smoke-testnet.sh

# Rebuild the recorded source commit and verify its deployed WASM hash
make verify-deployment NETWORK=testnet
```

[docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) covers identities, overrides and mainnet.

Example calls against the testnet contract:

```bash
ID=CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV
stellar contract invoke --id $ID --network testnet --source-account me -- \
  claim_folder --owner me --folder_name alice.folder
stellar contract invoke --id $ID --network testnet --source-account me -- \
  mint_portfolio --owner me --template_id 1 \
  --ipfs_cid bafkreiejxg6d3gqvi3737mcwxkv4u7gismaraxgv5zfoqtfuc3nbdgve7i
stellar contract invoke --id $ID --network testnet --source-account me --send=no -- \
  get_portfolio --owner me
```

## Contract build verification

Release WASMs embed SEP-0055 contract build metadata. This repository targets
SEP-0055 revision `0.4.1` (updated 2025-03-12), and records the source repository as:

```text
source_repo=github:D-Indexer/Indexer-Contract
```

Build and inspect it with a pinned Stellar CLI:

```bash
make build-optimized
stellar contract info meta --wasm target/stellar/indexer_contract.wasm
```

To verify a deployment, obtain the deployed WASM hash, download the exact WASM
from the network, and compare SHA-256 hashes. Then inspect its `source_repo`
entry and verify that the hash has a GitHub attestation from
`https://github.com/D-Indexer/Indexer-Contract` for the commit identified in the
attestation. This metadata contains no timestamp or local path, so rebuilding
the same source and pinned toolchain should reproduce the WASM.

## Public functions

"Signer" is the argument that must authorize the call (`require_auth`). Every write except
`initialize` first fails with `NotInitialized` (2) if the contract hasn't been initialized, and
extends the instance TTL. Reads have no signer and emit nothing.

The tables below are generated from the contract spec embedded in the optimized wasm plus
`docs/functions.meta.yaml`. Do not edit them by hand: run `make readme` after changing the
interface. CI runs `scripts/gen_readme_tables.py --check` and fails on drift.

`docs/functions.meta.yaml` is also the source of the authorization matrix. Every exported
function has an entry declaring `kind: read|write` and either `signers: [arg names]` (the
arguments that must authorize the call) or `signers: none`. CI fails when an exported function
has no meta entry. The auth tests are generated from this file: for each write, the generated
test invokes the function with `mock_auths` covering only the declared signers and asserts it
succeeds up to the auth check, then removes each signer in turn and asserts an auth failure,
and asserts that `env.auths()` equals exactly the declared signers. Adding a write therefore
requires a meta entry and gets an auth test automatically.

<!-- BEGIN GENERATED:functions -->
| Function | Arguments | Signer | Event | Errors |
|---|---|---|---|---|
| `initialize` | `admin: Address` | `admin` | `init` | `AlreadyInitialized` (1) |
| `queue_admin_change` | `admin: Address, op: AdminOp (Add \| Remove \| SetLeaseConfig \| Upgrade), target: Address` | `admin` (must be an admin) | `adm_q` | 2, `Unauthorized` (7), `AdminChangeQueueFull` (24); returns the `op_id` |
| `approve_admin_change` | `admin: Address, op_id: u32` | `admin` (must be an admin) | `adm_ap` | 2, 7, `AdminChangeNotFound` (22), `AlreadyApproved` (37); returns the approval count |
| `execute_admin_change` | `admin: Address, op_id: u32` | `admin` (must be an admin) | `adm_add` / `adm_rm`, then `adm_ex` | 2, 7, 22, `AdminChangeNotReady` (23), `AdminQuorumTooLow` (42), `AdminAlreadyExists` (10), `TooManyAdmins` (19), `AdminNotFound` (11), `CannotRemoveLastAdmin` (12) |
| `cancel_admin_change` | `admin: Address, op_id: u32` | `admin` (must be an admin) | `adm_cx` | 2, 7, 22 |
| `set_admin_quorum` | `admin: Address, quorum: u32` | `admin` (must be an admin) | `quorum_set` | 2, 7, `InvalidAmount` (20), `AdminQuorumTooLow` (42) |
| `upgrade` | `admin: Address, new_wasm_hash: BytesN<32>` | `admin` (must be an admin) | `upgraded` | 2, 7 |
| `claim_folder` | `owner: Address, folder_name: String` | `owner` (also covers the fee transfer) | `folder_cl` | 2, Folder name errors[^name], `FolderAlreadyClaimed` (16), `FolderNameTaken` (3); fee token transfer failure aborts the call |
| `claim_and_mint_v2` | `owner: Address, folder_name: String, template_id: u32, ipfs_cid: String, ttl_ledgers: Option<u32>` | `owner` (also covers the fee transfer) | `folder_cl`, `port_mint` | as `claim_folder` and `mint_portfolio`, plus `InvalidTtl` (42) when `ttl_ledgers` exceeds `max_entry_ttl` |
| `extend_owner_ttl_to` | `owner: Address, ledgers: u32` | `owner` | `ttl_ext` | 2, `FolderNotFound` (4), `InvalidTtl` (42) |
| `commit_claim` | `owner: Address, commitment: BytesN<32>` | `owner` | — | 2 |
| `reveal_claim` | `owner: Address, folder_name: String, salt: BytesN<32>` | `owner` (also covers the fee transfer) | `folder_cl` | 2, `CommitmentNotFound` (29), `RevealTooEarly` (31), `CommitmentMismatch` (30), then as `claim_folder` |
| `sponsored_claim` | `sponsor: Address, owner: Address, folder_name: String, deadline_ledger: u32` | `sponsor` (pays the fee) and `owner` | `folder_cl`, `claim_spon` | as `claim_folder`, `SponsorshipExpired` (38) |
| `renew_folder` | `owner: Address, periods: u32` | `owner` (pays the fee) | `folder_rn` | 2, `LeasesDisabled` (28), `InvalidRenewal` (27), 4, `LeaseHorizonExceeded` (38) |
| `set_claim_fee` | `admin: Address, token: Address, amount: i128, treasury: Address` | `admin` (must be an admin) | `fee_set` | 2, 7, `InvalidAmount` (20) |
| `set_price_tiers` | `admin: Address, tiers: PriceTiers` | `admin` (must be an admin) | — | 2, 7, `InvalidPriceTiers` (26) |
| `set_lease_config` | `admin: Address, period_days: u32, grace_days: u32` | `admin` (must be an admin) | — | 2, 7 |
| `claim_royalties` | `designer: Address, token: Address` | `designer` | `roy_claim` | 2, 20; returns the `i128` amount transferred (0 if nothing accrued) |
| `queue_withdraw_destination` | `admin: Address, destination: Address` | `admin` (must be an admin) | `wd_dest_q` | 2, 7, `AdminChangeQueueFull` (24); returns the `op_id` |
| `execute_withdraw_destination` | `admin: Address, op_id: u32` | `admin` (must be an admin) | `wd_dest_ex` | 2, 7, 22, 23 |
| `cancel_withdraw_destination` | `admin: Address, op_id: u32` | `admin` (must be an admin) | `wd_dest_cx` | 2, 7, 22 |
| `withdraw` | `admin: Address, token: Address, to: Address, amount: i128` | `admin` (must be an admin) | `withdraw` | 2, 7, 20, `InsufficientBalance` (21), `WithdrawDestinationNotAllowed` (39), `WithdrawTimelockRequired` (40), `DailyWithdrawLimitExceeded` (41) |
| `register_template` | `admin: Address, template_id: u32, metadata_uri: String` | `admin` (must be an admin) | `tmpl_reg` | 2, 7, `InvalidTemplateID` (17), `InvalidMetadataURI` (14), `TemplateAlreadyExists` (15), `TemplateLimitReached` (18) |
| `set_template_meta` | `admin: Address, template_id: u32, meta: TemplateMeta` | `admin` (must be an admin) | `tmpl_meta` | 2, 7, 17, `TemplateNotFound` (6), `InvalidTemplateMeta` (43) |
| `set_guardians` | `owner: Address, guardians: Vec<Address>, threshold: u32` | `owner` | — | 2, 4, `RecoveryInProgress` (34), `InvalidGuardians` (32) |
| `initiate_recovery` | `guardian: Address, owner: Address, new_owner: Address` | `guardian` | `rec_init` | 2, `NotGuardian` (33), 4, 34, `FolderAlreadyClaimed` (16) |
| `approve_recovery` | `guardian: Address, owner: Address` | `guardian` | `rec_appr` | 2, 33, `RecoveryNotFound` (35), `AlreadyApproved` (37) |
| `execute_recovery` | `owner: Address` | none (anyone) | `rec_exec` | 2, 35, `RecoveryNotReady` (36), 4, 16 |
| `cancel_recovery` | `owner: Address` | `owner` | `rec_cancel` | 2, 35 |
| `set_user_template` | `owner: Address, template_id: u32` | `owner` | `tmpl_set` | 2, `FolderNotFound` (4), 17, `TemplateNotFound` (6) |
| `mint_portfolio` | `owner: Address, template_id: u32, ipfs_cid: String` | `owner` | `port_mint` | 2, 4, `PortfolioAlreadyMinted` (13), 17, `InvalidCID` (8), `CidBadPrefix` (39), 6 |
| `update_portfolio` | `owner: Address, ipfs_cid: String` | `owner` | `port_upd` | 2, 8, `CidBadPrefix` (39), `PortfolioNotFound` (5), `UpdateTooSoon` (20) |
| `update_portfolio_v2` | `owner: Address, ipfs_cid: String, root: BytesN<32>` | `owner` | `port_upd` | 2, 8, 5, 20; sets the section Merkle root atomically with the CID |
| `verify_section` | `owner: Address, leaf: Bytes, proof: Vec<BytesN<32>>, index: u32` | none (read-only) | — | — ; returns `bool` |
| `get_portfolio_root` | `owner: Address` | `Option<BytesN<32>>` section Merkle root | — |
| `grant_access` | `owner: Address, viewer: Address, wrapped_key: Bytes` | `owner` | `grant` | 2, `InvalidWrappedKey` (42), `GrantLimitReached` (43) |
| `revoke_access` | `owner: Address, viewer: Address` | `owner` | `revoke` | 2, `GrantNotFound` (44) |
| `get_grant` | `owner: Address, viewer: Address` | `Option<Bytes>` wrapped key | — |
| `set_pricing_unit` | `admin: Address, unit: PricingUnit` | `admin` (must be an admin) | `price_cfg` | 2, 7, `InvalidPricingConfig` (45) |
| `set_payment_token` | `admin: Address, token: Address, decimals: u32, allowed: bool` | `admin` (must be an admin) | `pay_tok` | 2, 7, `InvalidAmount` (20) |
| `quote_claim_in` | `folder_name: String, token: Address` | none (read-only) | — | 9, `TokenNotAllowed` (46), `OraclePriceStale` (47), `OraclePriceDeviation` (48), `OraclePriceInvalid` (49) |
| `claim_folder_ref` | `owner: Address, folder_name: String, referrer_name: String, max_amount: i128` | `owner` (also covers the fee transfer) | `folder_cl`, `ref_paid` | as `claim_folder`, `SelfReferral` (50), `ReferrerNotActive` (51), `SlippageExceeded` (52) |
| `set_referral_config` | `admin: Address, referral_bps: u32, period_secs: u64, cap_per_period: i128` | `admin` (must be an admin) | `ref_cfg` | 2, 7, `InvalidReferralConfig` (53) |
| `claim_referral_rewards` | `referrer: Address, token: Address` | `referrer` | `ref_claim` | 2, 20; returns the `i128` amount transferred |
| `get_referral_balance` | `referrer: Address, token: Address` | `i128` accrued, unclaimed referral balance | — |
| `block_addresses` | `admin: Address, entries: Vec<(Address, String)>` | `admin` (must be an admin) | `blk_batch` | 2, 7, `BatchTooLarge` (42); atomic, all-or-nothing |
| `revoke_folders` | `admin: Address, entries: Vec<(String, String)>` | `admin` (must be an admin) | `rv_batch` | 2, 7, 42, 4; atomic, all-or-nothing |
| `flag_portfolios` | `admin: Address, entries: Vec<(Address, PortfolioStatus, String)>` | `admin` (must be an admin) | `flag_batch` | 2, 7, 42, 5; atomic, all-or-nothing |
| `request_connection` | `from: Address, to_name: String, kind: Symbol` | `from` | `conn_req` | 2, 4, `ConnectionLimitReached` (43), `ConnectionAlreadyExists` (44), `ConnectionSelf` (45) |
| `accept_connection` | `to: Address, from_name: String` | `to` | `conn_acc` | 2, 4, `ConnectionRequestNotFound` (46), 43, 44 |
| `remove_connection` | `caller: Address, other_name: String` | `caller` (either side) | `conn_rm` | 2, 4, `ConnectionNotFound` (47) |
| `set_paused` | `admin: Address, features: u32, paused: bool` | `admin` (must be an admin) | `paused` / `unpaused` | 2, 7, `FeaturePaused` (48), `UnpauseTimelockRequired` (49) |
| `set_user_template` | `owner: Address, template_id: u32` | `owner` | `tmpl_set` | 2, `FolderNotFound` (4), 17, `TemplateNotFound` (6), `SchemaMismatch` (44) |
| `mint_portfolio` | `owner: Address, template_id: u32, ipfs_cid: String` | `owner` | `port_mint` | 2, 4, `PortfolioAlreadyMinted` (13), 17, `InvalidCID` (8), 6, `SchemaMismatch` (44) |
| `import_batch` | `admin: Address, records: Vec<ImportRecord>` | `admin` (must be an admin) | `imported` | 2, 7, `ImportPhaseClosed` (45), `ImportRootMismatch` (46) |
| `finish_import` | `admin: Address, snapshot_root: BytesN<32>` | `admin` (must be an admin) | `import_done` | 2, 7, `ImportPhaseClosed` (45), `ImportRootMismatch` (46) |
| `update_portfolio_signed` | `owner_pubkey: BytesN<32>, ipfs_cid: String, nonce: u64, deadline_ledger: u32, sig: BytesN<64>` | none (any relayer; the owner's ed25519 signature over the domain-separated payload) | `port_upd` | 2, 8, 5, 20, `InvalidSignature` (42), `NonceAlreadyUsed` (43), `SignatureExpired` (44) |
| `batch_update_signed` | `updates: Vec<SignedUpdate>` | none (any relayer) | `port_upd` per entry | as `update_portfolio_signed`; at most `MAX_SIGNED_BATCH` (10) entries |
| `extend_owners_ttl` | `owners: Vec<Address>` | none (anyone) | — | 2; at most `MAX_TTL_BATCH` (20) owners; returns the `u32` count extended |
<!-- END GENERATED:functions -->

Notes:

- `mint_portfolio` requires a claimed Folder name and also sets the owner's selected template.
- `claim_and_mint` is the one-transaction onboarding path: it runs every check of `claim_folder`
  and `mint_portfolio` before writing anything, so a failure leaves no partial state. Both paths
  share the same check and apply code, so they cannot diverge.
- **Prepaid storage horizon.** `claim_and_mint_v2` takes an optional `ttl_ledgers` and
  `extend_owner_ttl_to(owner, ledgers)` raises the TTL of every persistent entry owned by
  `owner` to at least `ledgers` from the current ledger. Both are bounded by the network's
  `max_entry_ttl` (read from the host); a larger value fails with `InvalidTtl` (42). The default
  horizon is the ~120 days described in [docs/STORAGE.md](docs/STORAGE.md), and the network
  maximum is ~180 days per extension, so a longer horizon is reached by calling
  `extend_owner_ttl_to` again before the current TTL lapses.
  - **What you are buying:** the right for your Folder, portfolio and other persistent records to
    stay readable on-chain without anyone having to extend them. It is a storage rent prepayment,
    not a subscription and not a guarantee of permanence: if the TTL runs out the entries are
    archived and reads fail until they are restored.
  - **TTL is not ownership.** Extending a TTL never changes who owns the Folder, never transfers
    it, and never prevents an admin revoke or a guardian recovery. Ownership is the
    `FolderOwner`/`OwnerFolder` mapping and the portfolio token; TTL only controls how long the
    stored bytes remain live.
  - **Cost preview.** `can_claim` previews include the resource fee estimate for the requested
    horizon. The fee is not stored on-chain: read it from a simulation of the call
    (`stellar contract invoke --send=no` or `simulateTransaction`) and look at the
    `minResourceFee`/`resourceFee` field of the result. The rent component grows with
    `ttl_ledgers`, so simulate with the exact value you intend to submit.
- `set_user_template` also updates `template_id` on an existing portfolio.
- **Mint and update are two-phase.** Every validation, including the royalty quote and the
  min-update-interval check, runs before any write or token transfer. A failed validation never
  moves tokens. On success the mint assigns the token ID, appends the CID to the portfolio history
  and emits `port_mint`; each update appends one history entry (capped at the last 10 CIDs) and
  emits `port_upd`. `update_portfolio` returns `UpdateTooSoon` (20) inside the configured
  `get_min_update_interval` window.
- **Parallel-execution footprint.** A user mint or update writes only owner-keyed entries: no
  shared counter, usage tally or instance TTL write is performed on the user path. Token IDs are
  derived from the owner address rather than a global sequence, template usage is tracked per
  owner, and the instance TTL is extended only when it is below the threshold. The footprint
  table and the decision record are in [docs/STORAGE.md](docs/STORAGE.md).
- **Text records.** `get_records` returns the owner's records as a `Map<Symbol, String>`; the
  storage layout (per-key entries versus a single bounded map) and its measured cost are
  documented in [docs/STORAGE.md](docs/STORAGE.md).
- **Portfolio history.** `get_portfolio_history` returns the last 10 CIDs oldest first. The
  history is stored in a ring buffer, so an update writes one slot instead of rewriting the whole
  list; the benchmark and TTL trade-off are recorded in [docs/STORAGE.md](docs/STORAGE.md).
- **Front-running and commit-reveal.** `claim_folder` puts the name in the pending transaction,
  so an observer can submit the same claim with a higher fee and take it. For names worth
  protecting, use the two-phase claim:
  1. Pick a random 32-byte `salt` and compute
     `commitment = sha256(folder_name_bytes || salt || owner_xdr)` locally (`claim_commitment`
     computes the same value, but simulating it shows the name to the RPC node).
  2. `commit_claim(owner, commitment)`. Nothing about the name is stored or emitted. A new commit
     replaces the previous one.
  3. After at least `MIN_REVEAL_DELAY` (10) ledgers and within `REVEAL_WINDOW` (~1 day), call
     `reveal_claim(owner, folder_name, salt)`. It runs the normal claim path (validation, fee,
     `folder_cl`) and consumes the commit. If the claim fails, the commit is kept.

  Someone who reads the name from a pending reveal can only commit it in that ledger. Their reveal
  has to wait `MIN_REVEAL_DELAY` ledgers, and by then the honest reveal has landed. Because the
  owner is part of the hash and commits are stored per owner, a copied commitment is useless.
  Commits live in temporary storage with a TTL just above the reveal window.

  `claim_folder` stays available. It needs one transaction instead of two and no wait, and most
  names are not worth front-running. The cost of that convenience is that a single-step claim can
  be front-run.
- **Guardian recovery.** Every write needs `owner.require_auth()`, so a lost key would lose the
  Folder for good. `set_guardians` nominates up to `MAX_GUARDIANS` (5) distinct guardians (not the
  owner) and a `threshold` in `1..=len`; calling it again replaces the set. A guardian starts a
  recovery to a `new_owner` with `initiate_recovery`, which counts as that guardian's approval.
  Other guardians call `approve_recovery`. Once `threshold` approvals are in and `RECOVERY_DELAY`
  (~3 days) has passed, anyone can call `execute_recovery`; it needs no signature because the
  owner has lost their key. Execution moves every owner-keyed record to `new_owner` — the Folder
  name mappings (`FolderOwner`, `OwnerFolder`), `Portfolio` (with `owner` updated), `UserTemplate`,
  the guardian set, the portfolio token ID (`OwnerToken`/`TokenOwner`, so `owner_of(token_id)`
  returns `new_owner`), `PortfolioHistory`, `LastUpdate`, `PortfolioFlag`, the per-Folder text
  records and the payment address — and removes every key of the old owner. The list of
  owner-keyed storage keys lives in one registry in `src/storage.rs`, and a wildcard-free `match`
  makes adding a new owner-keyed key without registering it a compile error.
  - **Defence against malicious guardians:** until execution, the current owner can
    `cancel_recovery`. Approvals do not carry over to a later recovery. While a recovery is
    pending, `set_guardians` is refused, so the guardians cannot be swapped mid-recovery.
  - **Defence against a stolen owner key:** a thief holding the owner key could otherwise cancel
    every recovery forever. Once `>= RECOVERY_OVERRIDE_THRESHOLD` guardians (all of them, or
    `threshold + 1` when the set is larger than the threshold) have approved, the recovery becomes
    **uncancellable**: `cancel_recovery` fails with `RecoveryUncancellable` (39). A minority of
    malicious guardians cannot reach that supermajority, so an honest owner keeps the veto. See
    [docs/adr/0001-recovery-cancel-escalation.md](docs/adr/0001-recovery-cancel-escalation.md)
    for the threat table and the rejected alternatives.
  - `new_owner` must not hold a Folder or a portfolio, and must not be blocked. This is checked
    when the recovery starts, when it executes, and for every guardian on `initiate_recovery` and
    `approve_recovery`.
  - Only one recovery per owner can be pending. Recovery state is persistent and is deleted on
    execute or cancel.
- **Blocklist policy.** `block_address` is enforced through one helper,
  `access_control::require_not_blocked(env, &[&Address])`, which fails with `AddressBlocked` (38).
  A blocked address is refused as a claimer, sponsor, recovery target, guardian, designer
  (`submit_template`), payment address (`set_payment_address`) and template selector; royalties
  owed to a blocked designer are skipped rather than paid out. The full role-by-role table and
  rationale is in [docs/SECURITY.md](docs/SECURITY.md).
- **Revocation.** `revoke_folder` (admin-only) removes the name mappings and every owner-keyed
  record listed above, decrements the owner's `TemplateUsage` counter, burns the portfolio token
  ID (`port_burn`, `NextTokenId` is not reused), cancels any in-flight recovery with `rec_cancel`,
  and emits one `folder_rv` event listing what was removed. After a revoke, no getter returns data
  for the revoked owner or name except `get_revocation`.
- **Admin changes and upgrades are timelocked.** There are no direct `add_admin`, `remove_admin`
  or `upgrade` entry points. The admin set changes only through `queue_admin_change` followed by
  `execute_admin_change` once `ADMIN_TIMELOCK_LEDGERS` (~24h) have passed, or `cancel_admin_change`
  before then. An admin may remove itself as long as another admin remains. Upgrades are queued the
  same way with `AdminOp::Upgrade(wasm_hash)` and wait `UPGRADE_TIMELOCK_LEDGERS` (~3 days); the
  queued hash is emitted in `adm_q` so users and monitors can inspect the wasm before it goes live.
  Upload the wasm before queueing the upgrade. See [docs/SECURITY.md](docs/SECURITY.md) and
  [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).
- **Admin quorum (M-of-N approvals).** `admin_quorum` (default `1`, so existing deployments behave
  as before) is the number of distinct admins that must approve a queued admin change before
  `execute_admin_change` will run it. Queueing an operation counts as the proposer's first
  approval; other admins call `approve_admin_change(admin, op_id)` to add theirs, which emits
  `adm_ap [admin, op_id, approvals]`. Execution requires `approvals >= admin_quorum` **and** the
  timelock ETA; otherwise it fails with `AdminQuorumTooLow` (42) or `AdminChangeNotReady` (23).
  Approvals from an admin who has since been removed are discounted, so a removal can never leave
  a pending operation permanently unexecutable: `execute_admin_change` of a removal that would
  make the quorum unreachable fails with `AdminQuorumTooLow` (42) instead of silently stranding
  the queue. `set_admin_quorum` changes the quorum and enforces `1 <= quorum <= admin_count`.
  `get_admin_quorum` reads it back.
- **Template metadata, categories and schema compatibility.** `register_template` keeps the
  original `Template { template_id, metadata_uri, creator }` layout unchanged. The queryable
  attributes live under a separate key and are written with `set_template_meta(admin, template_id,
  TemplateMeta { category: Symbol, tags: Vec<Symbol>, min_schema: u32, max_schema: u32 })`, which
  emits `tmpl_meta`. `tags` is capped at `MAX_TEMPLATE_TAGS` (5) and `min_schema <= max_schema`;
  violations fail with `InvalidTemplateMeta` (43). `get_template_meta(template_id)` reads the
  record back (`None` if never set).
  - **Per-category index and bounds.** `list_templates_by_category(category, start, limit)` returns
    the template IDs in a category, in registration order, paginated by `start`/`limit` (at most
    `MAX_TEMPLATE_PAGE` = 25 per call, like `list_templates_page`). The index is a per-category
    `Vec<u32>` capped at `MAX_TEMPLATES_PER_CATEGORY` (256, the same as the global template cap),
    so a category can never grow past the global limit and the index stays bounded. Setting a
    template's category moves it between indexes; re-setting the same category is a no-op.
  - **Schema enforcement.** A portfolio declares a schema version. `mint_portfolio` and
    `set_user_template` check the template's `min_schema..=max_schema` against the portfolio's
    declared schema version and fail with `SchemaMismatch` (44) when the pair is incompatible, so
    an incompatible template is rejected at mint/switch time rather than at render time.
- **Resolver semantics.** `resolve` and `reverse` only return an owner for names in the `Active`
  lease state; names in grace, released, revoked or unknown states return `None`. Integrators that
  need to tell those states apart should call `resolve_with_status`, which returns the owner,
  the lease status and the expiry timestamp. `get_folder` and `get_identity` keep their existing
  error semantics (`FolderExpired` for grace, `FolderNotFound` for released).
- The fee for a name is `quote_claim(name)`. At most `MAX_PRICE_TIERS` (32) tiers may be
  configured. `sponsored_claim` charges the sponsor; `renew_folder` charges the owner one fee per
  period.
- **Pricing is a quote plus a receipt.** `quote_claim` returns a `FeeQuote { token, treasury,
  amount }` snapshot; `pricing::collect_fee(env, payer, &quote)` performs the transfer and returns
  the amount actually charged. When `amount == 0` no transfer happens and the receipt is zero. A
  fee that is not configured is never quoted as non-zero, so the quote and the transfer always
  agree. Callers put the receipt amount in the event (`folder_cl`, `folder_rn`, `claim_spon`) and
  never keep their own copy of the number.
- `set_claim_fee` makes `claim_folder` transfer `amount` of the SAC `token` from the owner to
  `treasury`. `amount` must be within `0..=MAX_CLAIM_FEE`; 0 disables the fee. Set `treasury` to the
  contract's own address to collect fees into the contract-held treasury; the transfer is then a
  self-transfer and the balance is unchanged.
- **Claim planning.** `check_claim` computes every fallible value (fee quote, lease expiry,
  release-on-expiry clean-up) and returns a `ClaimPlan`; `apply_claim` is infallible and only
  writes: it transfers `plan.fee`, writes the forward and reverse mappings together, writes
  `plan.expiry` when present, and emits `folder_cl` with `plan.fee`. A failed fee transfer leaves
  no mapping behind.
- **Fee mode and truth table.** `get_fee_mode()` returns the effective `FeeMode`
  (`Disabled`, `Flat` or `Tiered`) so UIs never have to infer it. `amount == 0` disables the fee
  *globally*, including any configured price tiers: no claim, sponsored claim or renewal is
  charged, and `quote_claim` returns `0` for every valid name. The `fee_set` event carries the
  effective mode as its last field.

  | Fee configured | `amount` | Tiers configured | `get_fee_mode()` | `quote_claim(name)` |
  |---|---|---|---|---|
  | no | — | no | `Disabled` | `0` |
  | no | — | yes | `Disabled` | `0` |
  | yes | `0` | no | `Disabled` | `0` |
  | yes | `0` | yes | `Disabled` | `0` (tiers ignored) |
  | yes | `> 0` | no | `Flat` | `amount` |
  | yes | `> 0` | yes | `Tiered` | first tier whose `max_label_len` covers the label, otherwise `amount` |

- **Lease configuration.** `set_lease_config` is timelocked like the other admin changes: it is
  queued with `queue_admin_change` (`AdminOp::SetLeaseConfig`) and only takes effect once
  `execute_admin_change` runs after `ADMIN_TIMELOCK_LEDGERS`. `period_days` must be within
  `MIN_LEASE_PERIOD_DAYS..=MAX_LEASE_PERIOD_DAYS` and `grace_days` within
  `MIN_GRACE_DAYS..=MAX_GRACE_DAYS` (`src/constants.rs`); out-of-range values fail with
  `InvalidLeaseConfig` (38).
- **Lease config changes are never retroactive.** The grace period in force when a name is claimed
  or renewed is stored with that name (`FolderLease { expiry, grace_secs }`), and `lease_state`
  reads the stored grace rather than the current config. Lowering or disabling leases therefore
  cannot shorten the grace of names that are already expiring.
- **Migration note.** Names claimed before this change have a `FolderExpiry` but no stored grace.
  On first read they are treated as having the grace period that was configured at the time of the
  upgrade (or `0` if leases were disabled); the next renewal writes the stored grace. No explicit
  migration call is required.
- **Royalties are pull-based.** When a paid template is minted or switched, the user's full
  payment is transferred into the contract in a single transfer and the designer's share is
  accrued as `RoyaltyBalance(designer, token) += share`; nothing is pushed to the designer
  during the user's transaction, so a designer with no trustline, a deauthorised or
  clawback-frozen account, or a contract account that rejects transfers can never block a
  mint or switch. The designer later calls `claim_royalties(designer, token)`, which transfers
  exactly the accrued balance and emits `roy_claim`; a repeated claim returns 0. The treasury
  share is accrued in the same way (as a claimable balance for the configured treasury) rather
  than transferred directly, so the user's transaction touches only the user and the contract.
  `get_royalty_balance(designer, token)` exposes the accrued amount, and `treasury_balance`
  reports the contract's total token balance alongside the accrued liabilities.
- **`withdraw` is liability-aware.** Accrued royalties (and any other claimable balances) are
  tracked per token in `Liabilities(token)`. `withdraw` rejects any amount above
  `balance - liabilities` with `InsufficientBalance`, so it can never drain funds owed to
  designers or users. Withdrawals to an address that is not on the `WithdrawDestination`
  allowlist, or above the per-call timelock threshold, must be queued with
  `queue_withdraw_destination` / `execute_withdraw_destination` and wait out
  `ADMIN_TIMELOCK_LEDGERS`; the allowlist itself is timelocked the same way. A rolling
  per-day limit (`MAX_WITHDRAW_PER_DAY`) is enforced in addition to `MAX_WITHDRAW_PER_CALL`.
  Each call is capped at `MAX_WITHDRAW_PER_CALL` (`src/constants.rs`) and amounts must be
  positive and not above the balance.
- **Paid templates.** `set_treasury` sets the address that receives the designer/treasury split,
  and `set_template_price(admin, template_id, price: TemplatePrice)` /
  `remove_template_price` set or clear the price of a registered template
  (`get_template_price` reads it back). `TemplatePrice` carries `designer`, `token`, `amount` and
  `designer_bps`; `amount` must be positive and `designer_bps` at most `MAX_BPS` (10 000), with
  the designer share accrued for pull-based `claim_royalties`. `remove_template_price` makes the
  template free again.
- **Text records and payment address.** `set_text_record` stores a key/value pair per owner
  (keys and values are length- and shape-checked, see [docs/VALIDATION.md](docs/VALIDATION.md)),
  and `set_payment_address` stores the address the owner wants payments sent to. Both are
  owner-only and require a claimed Folder name.
- **Verifiable domain links.** The reserved record key `link.domain` holds a canonical domain
  (lowercase, IDNA-normalised, no scheme, path or port; non-canonical values are rejected by the
  validator). Combined with a `FOLDER_NAME` / `FOLDER_OWNER` entry in the domain's
  `/.well-known/stellar.toml` or a DNS TXT record pointing back to the Folder and address, it
  forms a two-sided proof that the owner controls the domain. The exact format, the reference
  verifiers (TypeScript and Python) and the fixtures are described in
  [docs/LINKED_DOMAINS.md](docs/LINKED_DOMAINS.md); `scripts/stellar_toml.py` parses the
  stellar.toml side.
- **Bounded batch moderation.** `block_addresses`, `revoke_folders` and `flag_portfolios` apply
  up to `MAX_MODERATION_BATCH` items in one admin transaction. Each batch is atomic: if any item
  fails validation or is a no-op, the whole call reverts and nothing is written. A successful
  batch emits one summary event (`blk_batch`, `rv_batch`, `flag_batch`) carrying the item count
  and per-item results, and appends a single admin log entry. The bounds are derived from
  measured CPU, read and write limits; see [docs/SECURITY.md](docs/SECURITY.md).
- **Mutual connections.** `request_connection(from, to_name, kind)` stores a pending request in
  temporary storage; `accept_connection(to, from_name)` writes the edge
  `Connection(hash(min, max)) -> { kind, since }` and increments both owners' connection
  counters; `remove_connection(caller, other_name)` lets either side delete it. Each owner is
  capped at `MAX_CONNECTIONS` (500). There is no on-chain enumeration: `is_connected(a, b)`
  answers a single pair and the indexer builds the graph from the `conn_*` events. Connections
  follow recovery to the new owner and are removed on revoke.
- **Per-feature circuit breakers.** `set_paused(admin, features, paused)` toggles a bitflag set
  of `Feature`s (claims, mints, updates, economics, …). Pausing takes effect immediately and any
  admin can do it; unpausing is asymmetric and must go through the admin timelock. Paused entry
  points fail with `FeaturePaused` (48). Exit paths are never pausable: reads,
  `cancel_recovery`, `claim_royalties` and `extend_*_ttl` keep working with every feature
  paused. The incident runbook is in [docs/SECURITY.md](docs/SECURITY.md).
- **Lease renewal horizon.** `renew_folder` refuses any renewal that would put the expiry
  more than `MAX_LEASE_HORIZON_SECS` (10 years) ahead of the current ledger time, with
  `LeaseHorizonExceeded` (38). Renewing in several smaller steps up to the horizon works.
  The horizon is exposed by `get_limits`.
- **Time bases.** Delays are either wall-clock (`Seconds`) or ledger-count (`Ledgers`); the two
  types live in `src/time.rs` and cannot be mixed. The decision record is
  [docs/adr/0001-time-bases.md](docs/adr/0001-time-bases.md). In short:
  - **Wall-clock (seconds, `env.ledger().timestamp()`):** user-facing promises — lease period and
    grace, `RECOVERY_DELAY`, `ADMIN_TIMELOCK`, and the `minted_at` / `at` fields of portfolio
    records. These are compared against timestamps, so they keep their meaning when the ledger
    close time drifts.
  - **Ledger-count (ledgers, `env.ledger().sequence()`):** anti-front-running delays that only
    care about ordering — `MIN_REVEAL_DELAY`, `REVEAL_WINDOW`, the per-owner update interval, and
    the `deadline_ledger` of `sponsored_claim`.
  - `get_limits` returns every delay with its unit in the field name. Pending recoveries and
    queued admin changes created before the migration are still honoured: their stored ledger
    values are converted to timestamps on read, and `migrate` rewrites them in place.
- **Protocol limits.** The security-relevant constants are exposed by `get_limits` so clients do
  not hard-code them: `MIN_REVEAL_DELAY` (10 ledgers), `REVEAL_WINDOW` (~1 day),
  `RECOVERY_DELAY` (~3 days), `MAX_GUARDIANS` (5), `MAX_PRICE_TIERS` (32), `MAX_CID_HISTORY`
  (10 entries), `ADMIN_LOG_SIZE` (50 entries) and `MAX_BPS` (10 000). The values in
  `src/constants.rs` are pinned to the tables in this README by a CI check.
- **Portfolio status.** `set_portfolio_flag(admin, owner, status, reason)` requires an existing
  portfolio and takes a `PortfolioStatus`:
  - `Visible` — the default; the portfolio is shown and verifies.
  - `Flagged` — the portfolio is shown and still verifies, but the flag and reason are returned by
    `get_portfolio_status` so verifiers and the frontend can surface a warning.
  - `Hidden` — the portfolio is withheld from public reads: `verify_portfolio` returns `false`
    and `verify_folder` returns `false` for its Folder. `get_portfolio` still returns the record
    to its owner and to admins. The flag is cleared on burn or revoke, and every change is
    appended to the admin log.
- **Sponsored claims.** `sponsored_claim` takes a `deadline_ledger` that the owner signs together
  with the sponsor, owner and folder name, so a sponsor cannot bind a name the owner did not
  intend to claim after the deadline. A call submitted at or after `deadline_ledger` fails with
  `SponsorshipExpired` (38). Clients must also set a short `signatureExpirationLedger` on the
  owner's auth entry; see [docs/integrations/sponsorship.md](docs/integrations/sponsorship.md).
- **Relayed (gasless) portfolio updates.** `update_portfolio_signed` lets any relayer submit a
  portfolio update the owner signed off-chain, so the owner needs no XLM for fees. The payload is
  `(contract_id, network_passphrase_hash, owner_pubkey, ipfs_cid, nonce, deadline_ledger)`, hashed
  with SHA-256 and verified with `ed25519_verify` against `owner_pubkey`; the owner `Address` is
  derived from the pubkey. Nonces are per-owner and strictly increasing (`NonceAlreadyUsed` (43)),
  `deadline_ledger` is a ledger sequence (`SignatureExpired` (44)), and a signature for another
  contract or network fails with `InvalidSignature` (42). `batch_update_signed` applies up to
  `MAX_SIGNED_BATCH` (10) such updates in one transaction. Native auth-entry relaying remains the
  default path; the trade-offs are in
  [docs/adr/0002-signed-portfolio-updates.md](docs/adr/0002-signed-portfolio-updates.md).
- **Claim throughput limits.** `set_claim_limits` (timelocked via `queue_admin_change`) sets
  `max_claims_per_window` and `window_ledgers` (0 = off, the default), globally and per sponsor.
  Counters live in temporary storage under `ClaimBucket(window_id)` keys with a TTL just past the
  window, so writes spread across keys and expire on their own. Exceeding a limit fails with
  `ClaimLimitExceeded` (45). See [docs/STORAGE.md](docs/STORAGE.md) for the footprint and
  contention analysis.
- **Treasury-funded TTL pool.** `extend_owners_ttl` extends the persistent entries of up to
  `MAX_TTL_BATCH` (20) owners in one call and returns how many were extended. It is permissionless
  so a keeper bot can call it in batches; the budget policy is in
  [docs/STORAGE.md](docs/STORAGE.md) and the keeper is `scripts/ttl_keeper.py`.
- **Archived entries.** When a `Portfolio` or `FolderOwnerHash` entry is archived, writes that
  touch it fail in simulation with a `restorePreamble`. The TS client wrapper can restore and
  retry transparently (opt-in), and `scripts/restore-owner.sh <owner>` restores every owner key.
  See [docs/STORAGE.md](docs/STORAGE.md#when-entries-are-archived).

### Reads

| Function | Arguments | Returns | Errors |
|---|---|---|---|
| `get_admins` | — | `Vec<Address>` (empty before `initialize`) | — |
| `get_admin_log` | `start: u32, limit: u32` | `Vec<AdminLogEntry { seq, actor, action, subject, ledger }>`: the last `ADMIN_LOG_SIZE` (50) admin actions (`init`, `add_admin`, `rm_admin`, `reg_tmpl`) in chronological order; `start` is the offset from the oldest retained entry | — |
| `get_folder` | `folder_name: String` | owner `Address` | `FolderNotFound` (4) |
| `get_identity` | `owner: Address` | Folder name `String` | `FolderNotFound` (4) |
| `get_template` | `template_id: u32` | `Template { template_id, metadata_uri, creator }` | `InvalidTemplateID` (17), `TemplateNotFound` (6) |
| `get_template_hash` | `template_id: u32` | `Option<BytesN<32>>` | — |
| `list_templates` | — | `Vec<u32>` of registered IDs, in registration order | — |
| `list_templates_page` | `start: u32, limit: u32` | Up to 25 `Template` records, indexed in registration order | — |
| `get_claim_fee` | — | `Option<ClaimFee { token, amount, treasury }>` | — |
| `get_price_tiers` | — | `PriceTiers { by_len: Vec<(u32, i128)> }` | — |
| `claim_commitment` | `owner: Address, folder_name: String, salt: BytesN<32>` | `BytesN<32>` commitment for `commit_claim` | — |
| `quote_claim` | `folder_name: String` | `i128` fee for one claim or lease period | Folder name errors[^name] |
| `get_lease_config` | — | `Option<LeaseConfig { period_secs, grace_secs }>` | — |
| `get_folder_expiry` | `folder_name: String` | `Option<u64>` lease expiry timestamp | — |
| `get_limits` | — | `Limits` with the unit of every delay: `min_reveal_delay_ledgers`, `reveal_window_ledgers`, `recovery_delay_secs`, `admin_timelock_secs`, `min_update_interval_ledgers`, `max_lease_horizon_secs`, `max_withdraw_per_call`, `max_withdraw_per_day` | — |
| `get_ttl` | `owner: Address` | `Option<u32>` remaining TTL in ledgers of the owner's persistent entries | — |
| `get_royalty_balance` | `designer: Address, token: Address` | `i128` accrued, unclaimed royalty balance | — |
| `get_withdraw_destinations` | — | `Vec<Address>` allowlisted withdrawal destinations | — |
| `version` | — | `u32` contract version | — |
| `treasury_balance` | `token: Address` | contract's `i128` balance of `token` as reported by the token (includes accrued liabilities) | — |
| `tracked_balance` | `token: Address` | `i128` contract-accounted inflows of `token` that entered through tracked fee/royalty paths, independent of the token-reported balance | — |
| `withdrawable_balance` | `token: Address` | `i128` treasury amount that can be withdrawn: `min(treasury_balance, tracked_balance) - get_liabilities` | — |
| `get_liabilities` | `token: Address` | `i128` total accrued claimable balances of `token` | — |
| `get_guardians` | `owner: Address` | `Option<GuardianConfig { guardians, threshold }>` | — |
| `get_recovery` | `owner: Address` | `Option<Recovery { new_owner, approvals, initiated_at }>` (`initiated_at` is a ledger timestamp in seconds) | — |
| `get_user_template` | `owner: Address` | `Option<u32>` | — |
| `get_min_update_interval` | — | `u32` ledgers between updates per owner (0 = no limit) | — |
| `get_portfolio` | `owner: Address` | `PortfolioNFT { owner, template_id, ipfs_cid, minted_at, visibility }` | `PortfolioNotFound` (5) |
| `get_claim_limits` | — | `Option<ClaimLimits { max_claims_per_window, window_ledgers, max_sponsor_claims_per_window }>` | — |
| `get_signed_update_nonce` | `owner_pubkey: BytesN<32>` | `u64` next expected nonce for signed updates | — |
| `get_portfolio_status` | `owner: Address` | `PortfolioStatus` (`Visible`, `Flagged` or `Hidden`) | `PortfolioNotFound` (5) |
| `get_portfolio_history` | `owner: Address` | `Vec<CidEntry { cid, at }>`: the last 10 CIDs with ledger timestamps, oldest first (empty if never minted) | — |
| `verify_portfolio` | `owner: Address` | `bool`: whether the owner has a portfolio that is not `Hidden` | — |
| `get_portfolio_by_folder` | `folder_name: String` | `PortfolioNFT` for the Folder's owner | Folder name errors[^name], `FolderNotFound` (4), `PortfolioNotFound` (5) |
| `verify_folder` | `folder_name: String` | `bool`: whether the Folder resolves to a portfolio | Folder name errors[^name], `FolderNotFound` (4) |
[^name]: `InvalidFolderName` (9), `FolderNameBadChars` (42), `FolderNameBadHyphen` (43),
    `FolderNameTooLong` (44) or `FolderNameTooShort` (45), numbered as in `src/errors.rs`. See
    [docs/VALIDATION.md](docs/VALIDATION.md#rejection-reasons).

### Error codes

Codes are stable. New errors are appended and never renumbered.

The table below is the canonical numbering. It is generated from `src/errors.rs` and pinned by
[`errors.lock.json`](errors.lock.json), an append-only name → code map: CI fails if an existing
name changes its code, a code is reused, or an entry is deleted. Codes already deployed on testnet
keep their numbers; every other variant was assigned a fresh code above the previous maximum.
The full comparison of the five historical sources (deployed testnet wasm, the v0.1.0 upgrade
fixture, `errors.json`, this README and `src/errors.rs`) is in
[`docs/errors-reconciliation.md`](docs/errors-reconciliation.md).

<!-- BEGIN GENERATED:errors -->
| Code | Error | Code | Error |
|---|---|---|---|
| 1 | `AlreadyInitialized` | 11 | `AdminNotFound` |
| 2 | `NotInitialized` | 12 | `CannotRemoveLastAdmin` |
| 3 | `FolderNameTaken` | 13 | `PortfolioAlreadyMinted` |
| 4 | `FolderNotFound` | 14 | `InvalidMetadataURI` |
| 5 | `PortfolioNotFound` | 15 | `TemplateAlreadyExists` |
| 6 | `TemplateNotFound` | 16 | `FolderAlreadyClaimed` |
| 7 | `Unauthorized` | 17 | `InvalidTemplateID` |
| 8 | `InvalidCID` | 18 | `TemplateLimitReached` |
| 9 | `InvalidFolderName` | 19 | `TooManyAdmins` |
| 10 | `AdminAlreadyExists` | 20 | `InvalidAmount` |
| 21 | `InsufficientBalance` | 22 | `AdminChangeNotFound` |
| 23 | `AdminChangeNotReady` | 24 | `AdminChangeQueueFull` |
| 25 | `FolderExpired` | 26 | `InvalidPriceTiers` |
| 27 | `InvalidRenewal` | 28 | `LeasesDisabled` |
| 29 | `CommitmentNotFound` | 30 | `CommitmentMismatch` |
| 31 | `RevealTooEarly` | 32 | `InvalidGuardians` |
| 33 | `NotGuardian` | 34 | `RecoveryInProgress` |
| 35 | `RecoveryNotFound` | 36 | `RecoveryNotReady` |
| 37 | `AlreadyApproved` | 38 | `SponsorshipExpired` |
| 39 | `WithdrawDestinationNotAllowed` | 40 | `WithdrawTimelockRequired` |
| 41 | `DailyWithdrawLimitExceeded` | 42 | `InvalidTtl` |
| 41 | `DailyWithdrawLimitExceeded` | 42 | `InvalidWrappedKey` |
| 43 | `GrantLimitReached` | 44 | `GrantNotFound` |
| 45 | `InvalidPricingConfig` | 46 | `TokenNotAllowed` |
| 47 | `OraclePriceStale` | 48 | `OraclePriceDeviation` |
| 49 | `OraclePriceInvalid` | 50 | `SelfReferral` |
| 51 | `ReferrerNotActive` | 52 | `SlippageExceeded` |
| 53 | `InvalidReferralConfig` | | |
| 41 | `DailyWithdrawLimitExceeded` | 42 | `BatchTooLarge` |
| 43 | `ConnectionLimitReached` | 44 | `ConnectionAlreadyExists` |
| 45 | `ConnectionSelf` | 46 | `ConnectionRequestNotFound` |
| 47 | `ConnectionNotFound` | 48 | `FeaturePaused` |
| 49 | `UnpauseTimelockRequired` | | |
| 41 | `DailyWithdrawLimitExceeded` | 42 | `InvalidSignature` |
| 43 | `NonceAlreadyUsed` | 44 | `SignatureExpired` |
| 45 | `ClaimLimitExceeded` | | |
<!-- END GENERATED:errors -->

A machine-readable catalogue with user-facing messages is in [`errors.json`](errors.json),
generated from the doc comments in `src/errors.rs` (`make errors-json`; CI fails on drift) and
attached to each GitHub release. The TypeScript error map in
[`clients/ts-e2e/src/errors.ts`](clients/ts-e2e/src/errors.ts) is generated from the same source
and checked in CI, so the README, `errors.json`, the TS map and `src/errors.rs` always agree.
Clients that hard-coded the pre-reconciliation numbers should follow the migration note in
[`docs/errors-reconciliation.md`](docs/errors-reconciliation.md).

## How the backend indexer consumes events

The contract keeps no history or enumerable lists of users. The backend builds its queryable view
(owners, Folder names, portfolios, templates, admins) from contract events:

1. **Fetch.** Poll Soroban RPC `getEvents` with a `contractIds` filter set to the contract ID and
   page through with the returned cursor. Persist the cursor, because RPC only keeps events for a
   limited window of recent ledgers.
2. **Route.** `topics[0]` is a `Symbol` naming the event: `init`, `adm_add`, `adm_rm`,
   `adm_q`, `adm_ex`, `adm_cx`, `upgraded`, `folder_cl`, `claim_spon`, `folder_rn`, `tmpl_reg`,
   `tmpl_set`, `port_mint`, `port_upd`, `port_burn`, `fee_set`, `lease_cfg`, `withdraw`, `rec_init`,
   `rec_appr`, `rec_exec`, `rec_cancel`, `roy_claim`, `wd_dest_q`, `wd_dest_ex`, `wd_dest_cx`,
   `folder_rv`, `pay_set`, `rec_set`, `ttl_ext`. This list is kept in sync with
   `folder_rv`, `pay_set`, `rec_set`, `grant`, `revoke`, `price_cfg`, `pay_tok`, `ref_paid`,
   `ref_cfg`, `ref_claim`. This list is kept in sync with
   `folder_rv`, `pay_set`, `rec_set`, `blk_batch`, `rv_batch`, `flag_batch`, `conn_req`,
   `conn_acc`, `conn_rm`, `paused`, `unpaused`. This list is kept in sync with
   [docs/EVENTS.md](docs/EVENTS.md) by a test that fails on any emitted-but-undocumented or
   documented-but-unemitted topic.
3. **Decode.** The event `value` is an `ScVal::Vec` with the fields in a fixed order (for example,
   `port_mint` is `[owner, template_id, ipfs_cid]`). Decode by position and ignore any trailing
   fields you don't know about: fields are only ever appended.
4. **Apply.** Upsert by owner address: `folder_cl` → identity, `port_mint`/`port_upd` → portfolio
   CID, `port_burn` → delete the portfolio, `tmpl_set` → selected template *and* the portfolio's `template_id`, `tmpl_reg` → template
   cache plus an IPFS fetch of `metadata_uri`. Timestamps and tx hashes come from the `getEvents`
   envelope (`ledger`, `ledgerClosedAt`, `txHash`).
5. **Reconcile.** Use the read functions (`get_portfolio`, `get_identity`, `get_template`) to
   backfill or check individual records.

[docs/EVENTS.md](docs/EVENTS.md) is the contract between this repo and the backend: the field
order of every event, compatibility rules, recommended handling and real testnet output. Any PR
that changes `src/events.rs` must update it. Every event emitted anywhere in the test suite is
validated against `events.schema.json` (topic arity, field count and field types), and the test
run reports which topics were never emitted, so a schema violation fails CI.

## Repository layout

| Path | Contents |
|---|---|
| `src/lib.rs` | Public contract interface; delegates to the modules below |
| `src/identity_map.rs`, `template_registry.rs`, `nft_mint.rs` | Folder names, templates, portfolios |
| `src/royalties.rs` | Paid templates: price config, designer/treasury split, accrued royalty balances and claims |
| `src/pricing.rs` | SEP-40 oracle pricing, payment-token allowlist, slippage guard, referral rebates |
| `src/recovery.rs` | Guardian-based account recovery |
| `src/access_control.rs` | Admin and owner auth checks |
| `src/storage.rs`, `src/constants.rs` | All ledger I/O, TTL policy, limits |
| `crates/folder-validation` | The only implementation of the Folder name / CID / metadata URI rules, shared with the backend and JS |
| `src/validation.rs` | Adapters from the shared rules to `ContractError`; template ID and record rules |
| `src/validation.rs` | Folder name / CID / metadata URI / template ID / `link.domain` rules |
| `src/events.rs`, `src/errors.rs`, `src/types.rs` | Events, error codes, stored types |
| `src/test.rs`, `test_snapshots/` | Unit tests and tracked auth snapshots |
| `scripts/` | `deploy.sh`, `smoke-testnet.sh`, `multisig-admin-demo.sh`, `template_cids.py`, `interface_snapshot.py`, `sdk_canary.py`, `events_schema.py`, `errors_json.py` |
| `scripts/` | `deploy.sh`, `smoke-testnet.sh`, `multisig-admin-demo.sh`, `template_cids.py`, `interface_snapshot.py`, `events_schema.py`, `errors_json.py`, `stellar_toml.py` |
| `verifiers/` | Reference linked-domain verifiers (TypeScript and Python) with fixtures |
| `scripts/` | `deploy.sh`, `smoke-testnet.sh`, `multisig-admin-demo.sh`, `restore-owner.sh`, `ttl_keeper.py`, `template_cids.py`, `interface_snapshot.py`, `events_schema.py`, `errors_json.py` |
| `src/test.rs`, `test_snapshots/` | Unit tests, generated auth tests and tracked auth snapshots |
| `docs/functions.meta.yaml` | Per-function `kind` and `signers` declarations; drives the README tables and the generated auth matrix |
| `templates/` | Template metadata JSON and its CID manifest |
| `deployments/` | Deployment records per network |

## TypeScript bindings

CI (`.github/workflows/bindings.yml`) generates bindings with `stellar contract bindings typescript`
from the optimized wasm on every PR, builds them, smoke-tests them, and uploads the `npm pack`
tarball as the `indexer-contract-bindings-ts` artifact. Published releases attach the tarball as a
release asset. The default contract ID and network come from `deployments/testnet.json`.

Consume it from the frontend or backend:

```sh
npm install https://github.com/D-Indexer/Indexer-Contract/releases/download/<tag>/<tarball>.tgz
```

```ts
import { Client, networks } from "indexer-contract"; // package name as generated
const client = new Client({ ...networks.testnet, rpcUrl: "https://soroban-testnet.stellar.org" });
```

Locally: `make build-optimized bindings && cd bindings/ts && npm install && npm run build`.

Reference clients in [`clients/ts-e2e`](clients/ts-e2e) cover the off-chain halves of the
portfolio features: building the section Merkle tree (domain-separated `0x00`/`0x01` hashing,
salted leaves) for `verify_section`, and deriving the X25519 key, wrapping and unwrapping the
symmetric key for `grant_access` / `get_grant`. Shared test vectors live alongside them.

## Automation

| Workflow | Schedule | What it does | Secrets |
|---|---|---|---|
| `template-pinning.yml` | weekly | `scripts/pin-templates.sh --verify-only`: fetches each template CID from two gateways and compares sha256; manual runs can pin first | `PIN_TOKEN` (pinning only), optional `PIN_PROVIDER` variable |
| `testnet-reset.yml` | every 6h | `scripts/testnet-reset-check.sh`; if the contract is gone, redeploys, opens a PR updating `deployments/testnet.json` and an issue | `TESTNET_DEPLOYER_SECRET`, `BOT_TOKEN` |
| `sdk-canary.yml` | weekly | Builds and tests with the newest `soroban-sdk` and Stellar CLI (release candidates included) next to the pinned ones and compares interface and wasm size; keeps one `sdk-canary` issue open while the upgrade breaks something or changes the interface. Report only, pins are never changed | none |
| `smoke-scheduled.yml` | daily | Runs `scripts/smoke-testnet.sh`; on failure opens or comments on one `smoke-failure` issue, closes it on the next green run | none |
| `ttl-keeper.yml` | daily | Runs `scripts/ttl_keeper.py` to extend active owners' entries from the treasury-funded pool, capped by a per-run budget; alerts when the cap is hit | `TTL_KEEPER_SECRET` |

Script tests (mocked HTTP gateway and mocked `stellar` CLI): `make script-test`.

## Documentation

- [docs/EVENTS.md](docs/EVENTS.md): event schema (the backend depends on it)
- [docs/errors-reconciliation.md](docs/errors-reconciliation.md): canonical error codes, the five-source comparison and the client migration note
- [docs/STORAGE.md](docs/STORAGE.md): storage keys, bounds and TTL policy, including the prepaid
  horizon (`ttl_ledgers`, `extend_owner_ttl_to`) and why TTL is not ownership
- [docs/ECONOMICS.md](docs/ECONOMICS.md): recommended launch parameters, the simulation behind them and its assumptions
- [docs/VALIDATION.md](docs/VALIDATION.md): input rules with accepted and rejected examples
- [docs/SECURITY.md](docs/SECURITY.md): auth matrix, invariants, blocklist policy, known risks, and the threat model for private portfolios and encrypted key grants
- [docs/ECONOMICS.md](docs/ECONOMICS.md): fee pricing, the SEP-40 oracle section (staleness, deviation, decimals) and referral rebates
- [docs/LINKED_DOMAINS.md](docs/LINKED_DOMAINS.md): `link.domain` format, stellar.toml / DNS TXT proof records and reference verifiers
- [docs/SECURITY.md](docs/SECURITY.md): auth matrix, invariants, blocklist policy, known risks, incident runbook (circuit breakers)
- [docs/adr/0001-time-bases.md](docs/adr/0001-time-bases.md): which delays are wall-clock and which are ledger-count
- [docs/adr/0001-recovery-cancel-escalation.md](docs/adr/0001-recovery-cancel-escalation.md): recovery cancel escalation design
- [docs/adr/0002-signed-portfolio-updates.md](docs/adr/0002-signed-portfolio-updates.md): native auth-entry relaying vs. off-chain signed portfolio updates
- [docs/integrations/sponsorship.md](docs/integrations/sponsorship.md): sponsored claim deadlines and wallet requirements
- [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md): deploying and redeploying
- [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md): pre-release gates
- [docs/testnet-smoke-run.md](docs/testnet-smoke-run.md): recorded end-to-end testnet run
- [docs/runs/181-multisig-admin.md](docs/runs/181-multisig-admin.md): recorded 2-of-3 multisig admin run

## Contributing

1. Pick an issue labelled `good first issue`, `medium` or `hard` and comment that you're taking it.
2. Branch from `main` and run `make check` before you push. CI runs the same gates.
3. If you change a public function, event or error, update `docs/functions.meta.yaml` (including
   its `kind` and `signers` fields, which drive the generated authorization matrix), run
   `make readme` to regenerate the tables in this README, and update
   [docs/EVENTS.md](docs/EVENTS.md) in the same PR. Never renumber errors or reorder event fields.
   New errors are appended above the current maximum and recorded in `errors.lock.json`
   (`make errors-json`); CI rejects any change to an existing name → code mapping.
   Regenerate the interface snapshot (`scripts/interface_snapshot.py`) and the event schema
   (`make events-schema`) when the exported interface or events change.
4. Add a test for every behaviour change. Auth changes should update `test_snapshots/`
   with `make snapshots`; CI fails when the tracked snapshots are stale.

## License

[MIT](LICENSE)
