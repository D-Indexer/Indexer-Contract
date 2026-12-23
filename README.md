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
| `claim_folder` | `owner: Address, folder_name: String` | `owner` (also covers the fee transfer) | `folder_cl` | 2, `InvalidFolderName` (9), `FolderAlreadyClaimed` (16), `FolderNameTaken` (3); fee token transfer failure aborts the call |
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
| `set_user_template` | `owner: Address, template_id: u32` | `owner` | `tmpl_set` | 2, `FolderNotFound` (4), 17, `TemplateNotFound` (6), `SchemaMismatch` (44) |
| `mint_portfolio` | `owner: Address, template_id: u32, ipfs_cid: String` | `owner` | `port_mint` | 2, 4, `PortfolioAlreadyMinted` (13), 17, `InvalidCID` (8), 6, `SchemaMismatch` (44) |
| `update_portfolio` | `owner: Address, ipfs_cid: String` | `owner` | `port_upd` | 2, 8, `PortfolioNotFound` (5), `UpdateTooSoon` (20) |
| `import_batch` | `admin: Address, records: Vec<ImportRecord>` | `admin` (must be an admin) | `imported` | 2, 7, `ImportPhaseClosed` (45), `ImportRootMismatch` (46) |
| `finish_import` | `admin: Address, snapshot_root: BytesN<32>` | `admin` (must be an admin) | `import_done` | 2, 7, `ImportPhaseClosed` (45), `ImportRootMismatch` (46) |
<!-- END GENERATED:functions -->

Notes:

- `mint_portfolio` requires a claimed Folder name and also sets the owner's selected template.
- `claim_and_mint` is the one-transaction onboarding path: it runs every check of `claim_folder`
  and `mint_portfolio` before writing anything, so a failure leaves no partial state. Both paths
  share the same check and apply code, so they cannot diverge.
- `set_user_template` also updates `template_id` on an existing portfolio.
- **Mint and update are two-phase.** Every validation, including the royalty quote and the
  min-update-interval check, runs before any write or token transfer. A failed validation never
  moves tokens. On success the mint assigns the token ID, appends the CID to the portfolio history
  and emits `port_mint`; each update appends one history entry (capped at the last 10 CIDs) and
  emits `port_upd`. `update_portfolio` returns `UpdateTooSoon` (20) inside the configured
  `get_min_update_interval` window.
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
  and `set_template_price` / `remove_template_price` set or clear the price of a registered
  template (`get_template_price` reads it back). A price must be positive; `remove_template_price`
  makes the template free again.
- **Text records and payment address.** `set_text_record` stores a key/value pair per owner
  (keys and values are length- and shape-checked, see [docs/VALIDATION