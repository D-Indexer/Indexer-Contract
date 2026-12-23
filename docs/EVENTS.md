# Contract Events

Events are typed Soroban `#[contractevent]` structs in [`src/events.rs`](../src/events.rs). The
backend indexer (`Indexer-Backend`) depends on this file. Update it in the same PR as any change
to `src/events.rs`.

The machine-readable schema is [`events.schema.json`](../events.schema.json), generated from
`src/events.rs` by [`scripts/events_schema.py`](../scripts/events_schema.py). Regenerate it with
`make events-schema`; `make events-schema-check` (part of `make check` and CI) fails when the
committed file is stale. Do not edit the schema by hand.

## Encoding

Every event has:

- **topics**: a single `Symbol`, the short name below (`topics[0]`). No data fields are in topics.
- **data**: an `ScVal::Vec` holding the fields **in the order listed** (`data_format = "vec"`).

Compatibility rules:

- Fields are only ever **appended** to the end of an event's data vec. Decode positionally and
  ignore trailing elements you don't know about.
- Topic symbols are never renamed. A breaking change gets a new topic instead.

## Events

| Topic | Struct | Data (in order) | Emitted by |
|---|---|---|---|
| `init` | `ContractInitialized` | `admin: Address` | `initialize` |
| `adm_add` | `AdminAdded` | `admin: Address` (caller), `new_admin: Address` | `execute_admin_change` (`Add`) |
| `adm_rm` | `AdminRemoved` | `admin: Address` (caller), `target: Address` | `execute_admin_change` (`Remove`) |
| `adm_q` | `AdminChangeQueued` | `admin: Address`, `op_id: u32`, `target: Address`, `eta_ledger: u32`, `wasm_hash: BytesN<32>` (queued upgrades only) | `queue_admin_change` |
| `adm_ex` | `AdminChangeExecuted` | `admin: Address`, `op_id: u32`, `target: Address` | `execute_admin_change` |
| `adm_cx` | `AdminChangeCancelled` | `admin: Address`, `op_id: u32`, `target: Address` | `cancel_admin_change` |
| `upgraded` | `ContractUpgraded` | `admin: Address`, `old_version: u32`, `new_wasm_hash: BytesN<32>` | `execute_admin_change` (`Upgrade`) |
| `folder_cl` | `FolderClaimed` | `owner: Address`, `folder_name: String`, `fee_paid: i128` | `claim_folder`, `reveal_claim`, `sponsored_claim`, `claim_and_mint` |
| `claim_spon` | `ClaimSponsored` | `owner: Address`, `sponsor: Address`, `folder_name: String` | `claim_folder` (sponsored) |
| `folder_rn` | `FolderRenewed` | `owner: Address`, `folder_name: String`, `expires_at: u64` | `renew_folder` |
| `folder_rev` | `FolderRevoked` | `admin: Address`, `owner: Address`, `folder_name: String` | `revoke_folder` |
| `rec_init` | `RecoveryInitiated` | `owner: Address`, `guardian: Address`, `new_owner: Address`, `eta_ledger: u32` | `initiate_recovery` |
| `rec_appr` | `RecoveryApproved` | `guardian: Address`, `owner: Address`, `new_owner: Address` | `approve_recovery` |
| `rec_cancel` | `RecoveryCancelled` | `owner: Address`, `new_owner: Address` | `cancel_recovery` |
| `rec_exec` | `RecoveryExecuted` | `owner: Address`, `new_owner: Address` | `execute_recovery` |
| `tmpl_reg` | `TemplateRegistered` | `template_id: u32`, `metadata_uri: String`, `creator: Address` | `register_template`, `register_template_with_hash` |
| `tmpl_hash` | `TemplateHashRegistered` | `template_id: u32`, `content_sha256: BytesN<32>` | `register_template_with_hash` |
| `tmpl_set` | `TemplateAssigned` | `owner: Address`, `template_id: u32` | `apply_set_user_template` (via `set_user_template`) |
| `tmpl_price` | `TemplatePriceSet` | `admin: Address`, `template_id: u32`, `price: i128`, `token: Address` | `set_template_price` |
| `port_mint` | `PortfolioMinted` | `owner: Address`, `template_id: u32`, `ipfs_cid: String` | `mint_portfolio`, `claim_and_mint` |
| `port_upd` | `PortfolioUpdated` | `owner: Address`, `ipfs_cid: String`, `previous_cid: String` | `update_portfolio` |
| `fee_set` | `ClaimFeeSet` | `admin: Address`, `token: Address`, `amount: i128`, `treasury: Address`, `mode: u32` | `set_claim_fee` |
| `withdraw` | `Withdrawn` | `admin: Address`, `token: Address`, `to: Address`, `amount: i128` | `withdraw` |
| `roy_claim` | `RoyaltiesClaimed` | `designer: Address`, `token: Address`, `amount: i128` | `claim_royalties` |
| `wd_dest` | `WithdrawDestinationSet` | `admin: Address`, `token: Address`, `destination: Address`, `allowed: bool` | `set_withdraw_destination` |
| `lease_set` | `LeaseConfigSet` | `admin: Address`, `period_secs: u64`, `grace_secs: u64` | `set_lease_config` |
| `tiers_set` | `PriceTiersSet` | `admin: Address`, `tiers: Vec<(u32, i128)>` | `set_price_tiers` |
| `upd_int` | `MinUpdateIntervalSet` | `admin: Address`, `ledgers: u32` | `set_min_update_interval` |
| `guard_set` | `GuardiansSet` | `owner: Address`, `guardians: Vec<Address>`, `threshold: u32` | `set_guardians` |
| `commit` | `CommitmentRecorded` | `owner: Address` | `commit_claim` |
| `blk_add` | `AddressBlocked` | `admin: Address`, `address: Address`, `reason_code: u32` | `block_address` |
| `blk_rm` | `AddressUnblocked` | `admin: Address`, `address: Address` | `unblock_address` |
| `port_flag` | `PortfolioFlagSet` | `admin: Address`, `owner: Address`, `status: PortfolioStatus`, `reason_code: u32` | `set_portfolio_flag` |
| `tmpl_sub` | `TemplateSubmitted` | `submission_id: u32`, `designer: Address`, `metadata_uri: String` | `submit_template` |
| `tmpl_appr` | `TemplateSubmissionApproved` | `admin: Address`, `submission_id: u32`, `template_id: u32` | `approve_submission` |
| `tmpl_rej` | `TemplateSubmissionRejected` | `admin: Address`, `submission_id: u32`, `reason_code: u32` | `reject_submission` |
| `port_burn` | `PortfolioBurned` | `owner: Address`, `token_id: u32` | `revoke_folder` |
| `folder_rv` | `FolderRevoked` | `admin: Address`, `owner: Address`, `folder_name: String`, `token_id: u32`, `template_id: u32`, `recovery_cancelled: bool`, `records_removed: u32` | `revoke_folder` |
| `rec_esc` | `RecoveryEscalated` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32`, `eta_ledger: u32` | `approve_recovery` |
| `rec_cxl_ref` | `RecoveryCancelRefused` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32` | `cancel_recovery` |
| `migrated` | `Migrated` | `admin: Address`, `from_version: u32`, `to_version: u32` | `migrate` |
| `tok_backfill` | `TokenIdBackfilled` | `admin: Address`, `owner: Address`, `token_id: u32` | `backfill_token_id` |
| `port_upd_sig` | `PortfolioUpdatedSigned` | `owner: Address`, `ipfs_cid: String`, `previous_cid: String`, `nonce: u64`, `relayer: Address` | `update_portfolio_signed`, `batch_update_signed` |
| `claim_lim` | `ClaimLimitConfigSet` | `admin: Address`, `max_claims_per_window: u32`, `window_ledgers: u32` | `set_claim_limits` |
| `claim_spon_lim` | `SponsorClaimLimitSet` | `admin: Address`, `sponsor: Address`, `max_claims_per_window: u32` | `set_sponsor_claim_limit` |
| `ttl_ext` | `OwnerTtlExtended` | `admin: Address`, `owner: Address`, `extended_to: u32` | `extend_owners_ttl` |

### Fee mode on `fee_set` (#324)

`mode` is the effective fee mode at the time of the write, encoded as a `u32`:

| Value | Mode | Meaning |
|---|---|---|
| `0` | `Disabled` | Every claim is free, including names that match a configured tier. |
| `1` | `Flat` | `amount` is charged for every valid name; tiers are ignored. |
| `2` | `Tiered` | The price tier matching the label length is charged; `amount` is ignored. |

`amount == 0` always means `Disabled`, even when tiers are configured. Indexers should read
`mode` rather than inferring it from `amount` and the tier list; `get_fee_mode()` returns the same
value on-chain for UIs. The full truth table lives in the pricing docs.

### Privacy trade-off for `commit` (#325)

`commit_claim` emits `commit` with only the `owner` address. The commitment hash itself is
deliberately **not** included: the hash is the only secret that proves the owner's intent, and
publishing it on-chain before the reveal would let anyone front-run the claim. The event exists so
indexers can track that an owner has a pending commitment (and its ledger), not what it commits to.
The commitment becomes public when the claim is revealed via `folder_cl`.

### Changes for #324 and #325

- **New:** `lease_set`, `tiers_set`, `upd_int`, `guard_set`, `commit`.
- **Appended:** `mode` as the fifth field of `fee_set`. Decoders that read the first four fields
  keep working; treat a missing `mode` as `Disabled` when `amount == 0`, otherwise `Flat`.
- **Semantics:** `set_claim_fee(..., amount = 0)` disables fees globally, including tiers, and
  `fee_set.mode` reports `0` (`Disabled`).

### Queued upgrades (#321)

The direct `upgrade` entry point has been removed. A contract upgrade is now an admin change
queued through `queue_admin_change` with `AdminOp::Upgrade(wasm_hash)` and executed by
`execute_admin_change` once its ETA ledger has passed. Upgrades use a longer timelock than admin
set changes (`UPGRADE_TIMELOCK_LEDGERS`, 3 days).

- `adm_q` carries the proposed `wasm_hash` as an appended fifth field for upgrade operations.
  For `Add`/`Remove` operations the field is absent, so decoders that read only the first four
  fields keep working. Monitors should fetch the wasm for `wasm_hash` and verify it with
  `make verify-deployment` before the ETA.
- A queued upgrade can be cancelled with `cancel_admin_change`, which emits `adm_cx`.
- `upgraded` is now emitted by `execute_admin_change` (not by a direct `upgrade` call) and
  carries `old_version` as an appended second field, followed by `new_wasm_hash`. Decoders that
  read only `admin` keep working; read `old_version` to detect the version transition.

### Resolver semantics (#322)

`resolve` and `reverse` are the cross-contract lookup entry points used by consumer contracts
(such as `examples/folder-pay`). They now go through `identity_map` and return `None` unless the
name's lease state is `Active`. Names in grace, released, revoked or unknown states no longer
resolve to a previous holder.

Integrators that need to distinguish the states should call `resolve_with_status`, which returns
`ResolveResult { owner: Option<Address>, status: ResolveStatus, expiry: Option<u64> }` where
`status` is one of `Active`, `Grace`, `Released`, `Revoked` or `Unknown`. `owner` is `Some` only
when `status` is `Active`; `expiry` is the lease expiry ledger when known.

### `claim_and_mint` (#157)

- `claim_and_mint` emits the same two events as `claim_folder` followed by `mint_portfolio`, in
  that order and in the same transaction: `folder_cl`, then `port_mint`. Indexers need no new
  handling; apply them in event order.
- Both paths share one validation phase and one write phase, so `folder_cl.fee_paid` is always
  the amount actually transferred by the fee token (0 when no fee is configured), and no token
  transfer happens if any validation fails.

### Fee reporting (`folder_cl.fee_paid`)

- `fee_paid` is the amount returned by the fee receipt, i.e. the exact amount transferred from the
  payer to the configured treasury. It is never a separately computed quote.
- When no `ClaimFee` is configured, or the quoted amount is zero, no transfer is made and
  `fee_paid` is `0`.
- For `sponsored_claim`, the sponsor is the payer and `fee_paid` is the amount charged to the
  sponsor.
- If the treasury is the contract itself, the transfer is a self-transfer and `fee_paid` still
  reports the amount moved.

### Portfolio CID history and update rate limiting

- Every successful mint appends the minted CID to the owner's on-chain CID history, and every
  successful update appends the new CID. `get_portfolio_history(owner)` returns the entries in
  order, capped at the most recent 10.
- `update_portfolio` enforces a minimum interval between updates. An update inside the interval
  fails with `UpdateTooSoon` and emits no `port_upd`; indexers should not expect an event for a
  rejected update.
- `port_upd.previous_cid` is the CID stored immediately before the write, so a rejected update
  never advances the chain of CIDs.

### Royalties and withdrawals (#331, #332)

- **New:** `roy_claim` is emitted by `claim_royalties(designer, token)` with the exact amount
  transferred out of the contract. `amount` is always `> 0`; a claim with nothing accrued returns
  `0` and emits nothing.
- **New:** `wd_dest` is emitted when an admin adds (`allowed = true`) or removes
  (`allowed = false`) a withdrawal destination for a token.
- **Semantics:**
  - `mint_portfolio` and `set_user_template` no longer transfer the designer's royalty share to
    `price.designer`. The user's full payment is transferred to the contract once and the
    designer's share is accrued as `RoyaltyBalance(designer, token)`. The treasury share is
    accrued the same way and is included in `Liabilities(token)`.
  - `withdraw` can only move `balance - Liabilities(token)`, so accrued royalties and escrow are
    never drained. Withdrawals above the per-call threshold, or to a destination that is not
    allowlisted, go through the admin timelock and emit `adm_q` / `adm_ex` as usual before
    `withdraw`.
  - `renew_folder` rejects renewals whose new expiry is more than `MAX_LEASE_HORIZON_SECS` ahead
    of `now` with `InvalidRenewal`. The horizon is returned by `get_limits`.
- **Indexer:** on `roy_claim`, subtract `amount` from the designer's accrued royalty balance for
  `token` (or re-read `get_royalty_balance(designer, token)`). On `wd_dest`, update the
  withdrawal allowlist cache.

### Changes in #314 (event contract audit)

- **Deduplicated:** `contract_upgraded` was defined twice in `src/events.rs`. The surviving
  definition is the documented one: topic `upgraded`, data `admin: Address`,
  `new_wasm_hash: BytesN<32>`. The duplicate definition was removed; no topic or field order
  changed.
- **Restored / documented:** `claim_spon`, `folder_rn`, `folder_rev`, `rec_init`, `rec_appr`,
  `rec_cancel`, `rec_exec`, `tmpl_price`, `migrated`, `tok_backfill` are now emitted by their
  modules and listed in the table above with their field order.
- **Appended:** `previous_cid` as the third field of `port_upd` (see gap detection below).
- **Test:** the test suite asserts that the set of topics emitted by tests equals the set in
  this table and in README step 2, in both directions.

### Changes in the economics / soroban-sdk 29 update

- **New:** `fee_set`, `withdraw`.
- **Appended:** `fee_paid` as the third field of `folder_cl` (0 when no fee is configured).
  Decoders that read the first two fields keep working.
- **soroban-sdk 25.3.1 → 29.0.1:** on-chain event XDR encoding is unchanged apart from the
  appended field above. Test snapshots now record protocol 29 and spell the event type key
  `type` instead of `type_` (snapshot JSON only). Run `make sdk-compat` for the full report.

### Changes in the portfolio moderation update (#335)

- **Changed:** `port_flag` now carries `status: PortfolioStatus` (a typed enum) instead of
  `flag: u32`. The data vec keeps the same length and field order; decoders must map the variant
  name instead of an integer. Legacy `u32` values in storage stay readable (`0` → `Visible`,
  `1` → `Hidden`, `2` → `Flagged`).
- **Semantics:** `set_portfolio_flag` now requires an existing portfolio and clears the status on
  burn or revoke. `get_portfolio` exposes the status, `get_portfolio_status` reads it directly,
  and `verify_portfolio` returns `false` for `Hidden`. Flag changes are appended to the admin log.

### Changes for #349 (relayed signed portfolio updates)

- **New:** `port_upd_sig` is emitted by `update_portfolio_signed` and by each applied entry of
  `batch_update_signed`. It carries the same `owner` / `ipfs_cid` / `previous_cid` fields as
  `port_upd`, plus the consumed `nonce` and the `relayer` address that submitted the transaction.
  Indexers that already handle `port_upd` should apply `port_upd_sig` identically (including the
  `previous_cid` gap check) and additionally record the relayer and the consumed nonce.
- **Semantics:** the owner is derived from the 32-byte ed25519 public key in the signed payload;
  the signature covers the contract ID, the network passphrase hash, the owner, the CID, the
  nonce and the deadline ledger. Nonces are per-owner and strictly monotonic, so a replayed or
  out-of-order payload fails and emits nothing. A payload whose deadline ledger has passed fails
  and emits nothing. `batch_update_signed` applies entries in order and stops at the first
  invalid one; entries already applied before the failure keep their `port_upd_sig` events.
- **Indexer:** treat `port_upd_sig.nonce` as the owner's new expected nonce. If a nonce is lower
  than or equal to the last one seen for that owner, flag the event as a replay attempt.

### Changes for #350 (claim throughput limits)

- **New:** `claim_lim` reports the global claim limit configuration
  (`max_claims_per_window`, `window_ledgers`; `window_ledgers == 0` means limits are disabled).
  `claim_spon_lim` reports a per-sponsor override.
- **Semantics:** when enabled, claims are counted in temporary `ClaimBucket(window_id)` entries
  keyed by `ledger / window_ledgers`, so counters expire on their own just past the window. A
  claim over the global or per-sponsor limit fails with `ClaimLimitExceeded` and emits no
  `folder_cl`. Limits are disabled by default.
- **Indexer:** cache the limit configuration from `claim_lim` / `claim_spon_lim`; do not try to
  derive counters from events, since the buckets are temporary storage.

### Changes for #351 (treasury-funded rent pool)

- **New:** `ttl_ext` is emitted once per owner whose persistent entries were extended by
  `extend_owners_ttl`. `extended_to` is the new TTL ledger for the owner's entries.
- **Semantics:** `extend_owners_ttl` takes a bounded batch of owners, extends the TTL of each
  qualifying owner's entries, and returns the number of owners extended. Owners that do not
  qualify (for example, flagged portfolios) are skipped without emitting `ttl_ext`.
- **Indexer:** on `ttl_ext`, update the cached expiry for `owner` to `extended_to`.

### Changes in `feat/testnet-deploy`

- **New:** `init`, `adm_add`, `adm_rm`. Before this, admin changes emitted nothing.
- **Appended:** `creator` as the third field of `tmpl_reg`. Decoders that read the first two
  fields keep working.
- **New:** `tmpl_hash` is emitted separately by `register_template_with_hash`; `tmpl_reg` retains
  its existing payload so existing decoders need no changes. Its `content_sha256` is stored under
  `TemplateHash(template_id)` and is also readable with `get_template_hash`.
- **Semantics:**
  - `mint_portfolio` now also sets the owner's selected template. It emits only `port_mint`, so
    treat `port_mint.template_id` as the owner's current template.
  - `set_user_template` now also changes `template_id` on an already-minted portfolio. On
    `tmpl_set`, update the owner's portfolio record as well as the selection.
  - `set_user_template` is split into a read-only planning phase (`plan_set_user_template`) and
    an apply phase (`apply_set_user_template`). All writes — the owner's template selection, the
    `TemplateUsage` counter adjustments (decrement the previous template, increment the new one,
    saturating at zero) and the portfolio `template_id` sync — happen in apply. `tmpl_set` is
    emitted exactly once per effective change, from apply, and never for a no-op re-select of the
    owner's current template (which writes nothing and emits nothing).

## Indexer handling

| Topic | Suggested backend action |
|---|---|
| `init` | Seed the admin set with `admin` |
| `adm_add` / `adm_rm` | Add / remove the admin from the admin set |
| `adm_q` | Record the pending admin change; for upgrades, store `wasm_hash` and fetch/verify the wasm before `eta_ledger` |
| `adm_ex` | Mark the pending change as executed |
| `adm_cx` | Mark the pending change as cancelled |
| `upgraded` | Record the new contract version (`old_version` → `new_wasm_hash`) |
| `folder_cl` | Upsert identity `owner ↔ folder_name` (a re-claim of an expired name replaces the previous owner); record `fee_paid` as the amount actually transferred |
| `claim_spon` | Record the sponsor of the claim |
| `folder_rn` | Update the Folder's lease expiry |
| `folder_rev` | Mark the Folder name as revoked and drop the `owner ↔ folder_name` identity |
| `rec_init` / `rec_appr` / `rec_cancel` | Track the pending recovery (for owner and guardian notifications) |
| `rec_esc` | Mark the pending recovery as escalated: it can no longer be cancelled by the owner key and executes at `eta_ledger` |
| `rec_cxl_ref` | Record a refused cancel attempt (the owner key tried to cancel an escalated recovery). Alert the owner and guardians; do not clear the pending recovery |
| `rec_exec` | Re-key the identity: move the Folder name, portfolio and template selection from `owner` to `new_owner` and drop every record of `owner` |
| `port_burn` | Delete the portfolio row for `owner` and drop the token ID from any token index; the token ID is never reused |
| `folder_rv` | Delete every record of `owner` and `folder_name` (name mapping, portfolio, template selection, text records, payment address, guardian config, pending claim commit, pending recovery) and mark the name as revoked. `records_removed` is the count of deleted records for audit |
| `tmpl_reg` | Cache template `template_id → metadata_uri, creator` and fetch the metadata from IPFS |
| `tmpl_hash` | Cache `template_id → content_sha256`; hash the fetched metadata response bytes with SHA-256 and compare the lowercase hex digest with this value (or `get_template_hash`) before accepting the metadata |
| `tmpl_set` | Set the owner's template and the portfolio's `template_id` if one is minted |
| `tmpl_price` | Cache template `template_id → price, token` |
| `port_mint` | Insert the portfolio (`owner`, `template_id`, `ipfs_cid`), set the owner's template and seed the CID history with `ipfs_cid` |
| `port_upd` | Update the portfolio's `ipfs_cid`, append it to the CID history and use `previous_cid` to detect gaps (see below) |
| `port_flag` | Set the portfolio's moderation status (`Visible` / `Flagged` / `Hidden`) and retain the row for audit |
| `roy_claim` | Decrement the designer's accrued royalty balance for `token` by `amount`; reconcile with `get_royalty_balance(designer, token)` |
| `wd_dest` | Add (`allowed = true`) or remove (`allowed = false`) `destination` from the token's withdrawal allowlist |
| `withdraw` | Record the treasury outflow; it can never exceed `balance - Liabilities(token)` |
| `fee_set` | Cache the claim fee (`token`, `amount`, `treasury`) and the effective `mode`; show "fee disabled" when `mode == 0` |
| `lease_set` | Cache the lease `period_secs` and `grace_secs` used to compute expiry |
| `tiers_set` | Replace the cached price tier table |
| `upd_int` | Cache the minimum update interval in ledgers |
| `guard_set` | Replace the cached guardian set and threshold for `owner` |
| `commit` | Record that `owner` has a pending claim commitment (no hash is published) |
| `migrated` | Record the contract state version (`from_version → to_version`) |
| `tok_backfill` | Set the owner's `token_id` to the backfilled value |
| `port_upd_sig` | Apply like `port_upd` (update `ipfs_cid`, append to CID history, check `previous_cid`), record `relayer`, and store `nonce` as the owner's last consumed nonce |
| `claim_lim` | Cache the global claim limit (`max_claims_per_window`, `window_ledgers`); `window_ledgers == 0` disables limits |
| `claim_spon_lim` | Cache the per-sponsor claim limit for `sponsor` |
| `ttl_ext` | Update the cached expiry for `owner` to `extended_to` |

### Revocation and recovery escalation

`revoke_folder` is a complete moderation action. It emits `port_burn` (when the owner had a
portfolio token) followed by a single `folder_rv` summarising the removal. After `folder_rv`:

- No getter returns data for the revoked owner or name except `get_revocation`, which keeps the
  revocation record for audit.
- Any in-flight recovery for that owner is cancelled; `folder_rv.recovery_cancelled` is `true`
  and the recovery can no longer execute.
- `TemplateUsage` for the owner's template is decremented, so usage counters stay consistent.

Recovery escalation: when a recovery reaches `override_threshold` guardian approvals,
`approve_recovery` emits `rec_esc` and the recovery becomes uncancellable by the owner key. A
`cancel_recovery` call against an escalated recovery is refused, emits `rec_cxl_ref`, and leaves
the recovery pending. Indexers should treat `rec_cxl_ref` as a security signal (the owner key may
be compromised) and surface it to the owner and guardians.

### Portfolio moderation flags

`PortfolioStatus(owner)` is the authoritative on-chain moderation signal. It is a typed
`#[contracttype]` enum, serialized in event data as its variant name (`"Visible"`, `"Flagged"`,
`"Hidden"`):

- `Visible` — no moderation action. The key is removed from storage, so an absent key also means
  `Visible`.
- `Flagged` — under review. Frontends should keep it visible only when their review policy allows
  it, and backends should retain the portfolio row for audit and recovery.
- `Hidden` — hidden. Frontends should hide the portfolio content and do not delete its record.

`set_portfolio_flag` requires an existing portfolio for `owner`; flagging an owner without a
portfolio fails. The status is cleared (back to `Visible`) when the portfolio is burned or the
owner's folder is revoked. An owner `update_portfolio` must not clear an existing status.

The backend should consume `port_flag` by setting `get_portfolio_status(owner)` semantics:
`(admin, owner, status, reason_code)`. `get_portfolio` also returns the current status, and
`verify_portfolio` returns `false` for `Hidden` (see the verification docs).

Legacy `u32` values written before the enum migration remain readable: `0` → `Visible`,
`1` → `Hidden`, `2` → `Flagged`. New writes always use the enum.

Flag changes are also recorded in the admin log, so `get_admin_log` reflects every
`set_portfolio_flag` call.

Ledger sequence, close time and tx hash come from the RPC `getEvents` envelope, so they aren't
duplicated in event data. Use `ledger_closed_at` as the mint or update time. `minted_at` is also
stored on-chain and returned by `get_portfolio`.

## Gap detection for `port_upd`

`port_upd` now carries `previous_cid` as its last data field: the CID that was stored on-chain
immediately before this update. Positional decoders that read only `owner` and `ipfs_cid` keep
working; the new field is appended, never inserted.

Use it to detect missed events:

- Keep the last CID you indexed per owner (from `port_mint.ipfs_cid` or the previous
  `port_upd.ipfs_cid`).
- On each `port_upd`, compare the stored CID with `previous_cid`:
  - **equal** → the chain is contiguous; apply `ipfs_cid` and store it.
  - **different** → at least one `port_upd` was missed (or the record is stale). Do not trust the
    incremental state: re-read the portfolio with `get_portfolio(owner)` and re-sync, then log the
    gap for the owner.
- `previous_cid` is the CID before the write, so a self-update (same CID) yields
  `previous_cid == ipfs_cid`; treat that as a no-op, not a gap.
- Events are ordered per ledger; if several `port_upd` events for one owner land in the same
  ledger, apply them in event order and check each `previous_cid` against the running value.
- Updates rejected by the minimum-interval check (`UpdateTooSoon`) emit no `port_upd`, so a gap
  in the CID chain always means a missed event, never a rate-limited update.

## Example (testnet)

Output of `stellar events --id <CONTRACT_ID> --network testnet --output json` for the deployment
in [`deployments/testnet.json`](../deployments/testnet.json):

```json
{"ledger":5647760,"event_name":"ContractInitialized","prefix_topics":["init"],"params":{"admin":"GCFADTAQUXYFXUW7G65YXIQTTDORMT72FFTUYFEEUXJZDNAYTD2RXMBZ"}}
{"ledger":5647768,"event_name":"TemplateRegistered","prefix_topics":["tmpl_reg"],"params":{"template_id":1,"metadata_uri":"ipfs://bafkreiejxg6d3gqvi3737mcwxkv4u7gismaraxgv5zfoqtfuc3nbdgve7i","creator":"GCFADTAQUXYFXUW7G65YXIQTTDORMT72FFTUYFEEUXJZDNAYTD2RXMBZ"}}
{"ledger":5647861,"event_name":"FolderClaimed","prefix_topics":["folder_cl"],"params":{"owner":"GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM","folder_name":"smoke-1794262900.folder"}}
{"ledger":5647869,"event_name":"PortfolioMinted","prefix_topics":["port_mint"],"params":{"owner":"GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM","template_id":1,"ipfs_cid":"bafkreie33ewzcjvpo3gldpvqgevtoy4oaygkqri3cwxqr6o6lsqc4jqvwu"}}
{"ledger":5647878,"event_name":"PortfolioUpdated","prefix_topics":["port_upd"],"params":{"owner":"GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM","ipfs_cid":"bafkreifwfa7v77kn2om36djjtqiwqykldpady3ytsfbqkqgcrfilhjqtnu"}}
```

The CLI shows `params` with field names decoded from the contract spec. On the wire, the data is
the positional vec described above.

## Lease horizon

`renew_folder(owner, periods)` charges `quote × periods` at the current price, so renewals are
capped at `MAX_LEASE_HORIZON_SECS` ahead of the current ledger time. A renewal whose new expiry
would exceed `now + MAX_LEASE_HORIZON_SECS` fails with `InvalidRenewal`. Renewing in several
smaller steps up to the horizon is allowed. The horizon is exposed by `get_limits`.

## Royalty claims

Designer royalties are pull-based: minting or switching a template accrues the designer's share
in `RoyaltyBalance(designer, token)` instead of transferring it during the user's transaction.
Designers call `claim_royalties(designer, token)` (with the designer's auth) to move the accrued
amount out; the call returns the amount transferred and emits `roy_claim`. A second claim with
nothing new accrued returns `0` and emits no event. `get_royalty_balance(designer, token)` reads
the current accrued balance.

## Error semantics relevant to indexing

- `ContractError` variants are append-only: existing numeric codes never change, and new variants
  are added at the end of the enum. `errors.json` is generated from `src/errors.rs` by
  `make errors-json`; do not edit it by hand.
- A failed call emits no events. In particular, a claim that fails the fee transfer leaves no
  `folder_cl` and no mapping behind, and a mint or update that fails validation emits no
  `port_mint` / `port_upd` and performs no token transfer.
- An expired reveal window is reported with a dedicated error rather than `CommitmentNotFound`,
  so indexers and frontends can distinguish "too late" from "unknown commitment".

## Relayed signed updates (#349)

`update_portfolio_signed(owner_pubkey, cid, nonce, deadline, sig)` lets any relayer submit a
portfolio update on behalf of an owner who signed the payload off-chain. The owner `Address` is
derived from `owner_pubkey`. The signed message is domain-separated with the contract ID and the
network passphrase hash, so a signature valid on one network or contract is rejected on another.
`nonce` is per-owner and strictly monotonic; `deadline` is a ledger sequence after which the
payload is rejected. `batch_update_signed` applies a bounded list of such payloads in one
transaction.

## Claim throughput limits (#350)

When `window_ledgers` is non-zero, claims are limited per ledger window, globally and per
sponsor. Counters live in temporary storage keyed by `window_id = ledger / window_ledgers` and
expire just past the window, so no cleanup call is needed. Exceeding a limit fails with
`ClaimLimitExceeded` and emits no events. Limits are disabled by default.

## Treasury-funded TTL extensions (#351)

`extend_owners_ttl(owners)` extends the persistent-entry TTL for a bounded batch of qualifying
owners and returns the number extended. Each extended owner emits `ttl_ext` with the new TTL
ledger. The keeper script (`scripts/ttl_keeper.py`) and its scheduled workflow call this entry
point within a per-epoch budget.

## Known limitations

- Events carry no schema version field ([#137](https://github.com/D-Indexer/Indexer-Contract/issues/137)).
- The topic list in this file and in README step 2 is checked by a test; adding an event
  requires updating both.
- `owner` is in data rather than topics, so RPC topic filters can't select one owner's events.
  Filter by contract ID and route on `topics[0]` instead.
