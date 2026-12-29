# Contract Events

Privacy-sensitive values should not be emitted directly. Use the digest/count guidance in
[`docs/SECURITY.md`](SECURITY.md) and ADR 0003.

Indexers should run `tools/replay/gap_check.py` on decoded fixtures and alert when a sequence is
missing. The ledger/transaction/event tuple remains the durable idempotency key.

Events are typed Soroban `#[contractevent]` structs in [`src/events.rs`](../src/events.rs). The
backend indexer (`Indexer-Backend`) depends on this file. Update it in the same PR as any change
to `src/events.rs`.

The machine-readable schema is [`events.schema.json`](../events.schema.json), generated from
`src/events.rs` by [`scripts/events_schema.py`](../scripts/events_schema.py). Regenerate it with
`make events-schema`; `make events-schema-check` (part of `make check` and CI) fails when the
committed file is stale. Do not edit the schema by hand.

## Encoding

The versioned topic migration is defined in [ADR 0002](adr/0002-versioned-event-topics.md).
Consumers should accept both the legacy single-symbol form and the namespaced `folder/v1/action`
form while `INDEXER_EVENT_COMPAT` is enabled.

Every event has:

- **topics**: `topics[0]` is a `Symbol`, the short name below. No data fields are in topics.
  Owner-filtered variants (`folder_cl`, `port_mint`, `port_upd`, `tmpl_set`) are emitted twice:
  first the full event, then a duplicate with the static `Symbol("owner")` as `topics[1]`, so
  indexers can filter by owner. The duplicate still carries `owner` as its first data field.
- **data**: an `ScVal::Vec` holding the fields **in the order listed** (`data_format = "vec"`).
  Owner-filtered duplicates carry only the leading summary fields documented in the table.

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
| `adm_ap` | `AdminChangeApproved` | `admin: Address`, `op_id: u32`, `approvals: u32` | `approve_admin_change` |
| `adm_ex` | `AdminChangeExecuted` | `admin: Address`, `op_id: u32`, `target: Address` | `execute_admin_change` |
| `adm_cx` | `AdminChangeCancelled` | `admin: Address`, `op_id: u32`, `target: Address` | `cancel_admin_change` |
| `upgraded` | `ContractUpgraded` | `admin: Address`, `old_version: u32`, `new_wasm_hash: BytesN<32>` | `execute_admin_change` (`Upgrade`) |
| `folder_cl` | `FolderClaimed` | `owner: Address`, `folder_name: String`, `fee_paid: i128`, `expiry: Option<u64>` | `claim_folder`, `reveal_claim`, `sponsored_claim`, `claim_and_mint` (plus owner-filtered duplicate `[owner, folder_name]`) |
| `claim_spon` | `ClaimSponsored` | `owner: Address`, `sponsor: Address`, `folder_name: String` | `claim_folder` (sponsored) |
| `folder_rn` | `FolderRenewed` | `owner: Address`, `folder_name: String`, `expiry: u64`, `fee_paid: i128` | `renew_folder` |
| `rec_init` | `RecoveryStarted` | `guardian: Address`, `owner: Address`, `new_owner: Address` | `initiate_recovery` |
| `rec_appr` | `RecoveryApprovedEvent` | `guardian: Address`, `owner: Address`, `approvals: u32` | `approve_recovery` |
| `rec_cxl` | `RecoveryCancelledEvent` | `owner: Address`, `new_owner: Address` | `cancel_recovery`, `revoke_folder` |
| `rec_exec` | `RecoveryExecuted` | `owner: Address`, `new_owner: Address`, `folder_name: String` | `execute_recovery` |
| `tmpl_reg` | `TemplateRegistered` | `template_id: u32`, `metadata_uri: String`, `creator: Address`, `seq: u64` | `register_template`, `register_template_with_hash` |
| `tmpl_hash` | `TemplateHashRegistered` | `template_id: u32`, `content_sha256: BytesN<32>` | `register_template_with_hash` |
| `tmpl_meta` | `TemplateMetaSet` | `template_id: u32`, `category: Symbol`, `tags: Vec<Symbol>`, `min_schema: u32`, `max_schema: u32` | `set_template_meta`, `approve_submission` |
| `tmpl_set` | `TemplateAssigned` | `owner: Address`, `template_id: u32` | `apply_set_user_template` (via `set_user_template`) |
| `tmpl_price` | `TemplatePriceSet` | `admin: Address`, `template_id: u32`, `price: i128`, `token: Address` | `set_template_price` |
| `port_mint` | `PortfolioMinted` | `owner: Address`, `template_id: u32`, `ipfs_cid: String`, `slot: u32`, `seq: u64` | `mint_portfolio`, `claim_and_mint` (plus owner-filtered duplicate `[owner, template_id, ipfs_cid]`) |
| `port_upd` | `PortfolioUpdated` | `owner: Address`, `ipfs_cid: String`, `previous_cid: String` | `update_portfolio` (plus owner-filtered duplicate `[owner, ipfs_cid]`) |
| `fee_set` | `ClaimFeeSet` | `admin: Address`, `token: Address`, `amount: i128`, `treasury: Address`, `mode: u32` | `set_claim_fee` |
| `withdraw` | `Withdrawn` | `admin: Address`, `token: Address`, `to: Address`, `amount: i128` | `withdraw` |
| `roy_claim` | `RoyaltiesClaimed` | `designer: Address`, `token: Address`, `amount: i128` | `claim_royalties` |
| `wd_dest` | `WithdrawDestinationSet` | `admin: Address`, `token: Address`, `destination: Address`, `allowed: bool` | `set_withdraw_destination` |
| `lease_set` | `LeaseConfigSet` | `admin: Address`, `period_secs: u64`, `grace_secs: u64` | `set_lease_config` |
| `tiers_set` | `PriceTiersSet` | `admin: Address`, `tiers: Vec<(u32, i128)>` | `set_price_tiers` |
| `upd_int` | `MinUpdateIntervalSet` | `admin: Address`, `ledgers: u32` | `set_min_update_interval` |
| `guard_set` | `GuardiansSet` / `GuardiansConfigured` | `owner: Address`, `guardians: Vec<Address>`, `threshold: u32` | `set_guardians` |
| `commit` | `CommitmentRecorded` | `owner: Address` | `commit_claim` |
| `blk_add` | `AddressBlocked` | `admin: Address`, `address: Address`, `reason_code: u32` | `block_address` |
| `blk_rm` | `AddressUnblocked` | `admin: Address`, `address: Address` | `unblock_address` |
| `port_flag` | `PortfolioFlagSet` | `admin: Address`, `owner: Address`, `flag: u32`, `reason_code: u32`, `status: PortfolioStatus` | `set_portfolio_flag` |
| `port_stat` | `PortfolioStatusChanged` | `admin: Address`, `owner: Address`, `status: PortfolioStatus`, `reason_code: u32` | `set_portfolio_flag` |
| `tmpl_sub` | `TemplateSubmitted` | `submission_id: u32`, `designer: Address`, `metadata_uri: String` | `submit_template` |
| `tmpl_appr` | `TemplateSubmissionApproved` | `admin: Address`, `submission_id: u32`, `template_id: u32` | `approve_submission` |
| `tmpl_rej` | `TemplateSubmissionRejected` | `admin: Address`, `submission_id: u32`, `reason_code: u32` | `reject_submission` |
| `port_burn` | `PortfolioBurned` | `owner: Address`, `token_id: u64` | `revoke_folder` |
| `folder_rv` | `FolderRevoked` | `admin: Address`, `folder_name: String`, `owner: Address`, `reason_code: u32`, `recovery_cancelled: bool`, `template_usage_decremented: bool`, `token_burned: bool` | `revoke_folder` |
| `rec_esc` | `RecoveryEscalated` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32`, `eta_ledger: u32` | `approve_recovery` |
| `rec_cxl_ref` | `RecoveryCancelRefused` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32` | `cancel_recovery` |
| `migrated` | `Migrated` | `admin: Address`, `from_version: u32`, `to_version: u32` | `migrate` |
| `tok_backfill` | `TokenIdBackfilled` | `admin: Address`, `owner: Address`, `token_id: u32` | `backfill_token_id` |
| `ttl_ext` | `OwnerTtlExtended` | `owner: Address`, `ttl_ledgers: u32` | `extend_owner_ttl_to` |
| `ref_paid` | `ReferralPaid` | `referrer: Address`, `owner: Address`, `amount: i128` | `claim_folder_ref` |
| `grant` | `AccessGranted` | `owner: Address`, `viewer: Address`, `wrapped_key_len: u32` | `grant_access` |
| `revoke` | `AccessRevoked` | `owner: Address`, `viewer: Address` | `revoke_access` |
| `port_root` | `PortfolioRootSet` | `owner: Address`, `root: BytesN<32>` | `update_portfolio_v2` |
| `price_unit` | `PricingUnitSet` | `admin: Address`, `oracle: Address`, `max_staleness_secs: u64`, `max_deviation_bps: u32` | `set_pricing_unit` |
| `pay_token` | `PaymentTokenSet` | `admin: Address`, `token: Address`, `decimals: u32`, `allowed: bool` | `set_payment_token` |

| `blk_batch` | `AddressesBlockedBatch` | `admin: Address`, `count: u32`, `reason_code: u32` | `block_addresses` |
| `rev_batch` | `FoldersRevokedBatch` | `admin: Address`, `count: u32`, `records_removed: u32` | `revoke_folders` |
| `flag_batch` | `PortfoliosFlaggedBatch` | `admin: Address`, `count: u32`, `status: PortfolioStatus`, `reason_code: u32` | `flag_portfolios` |
| `conn_req` | `ConnectionRequested` | `from: Address`, `to_name: String`, `kind: Symbol` | `request_connection` |
| `conn_acc` | `ConnectionAccepted` | `from: Address`, `to: Address`, `kind: Symbol`, `since: u64` | `accept_connection` |
| `conn_rm` | `ConnectionRemoved` | `remover: Address`, `from: Address`, `to: Address` | `remove_connection` |
| `feat_pause` | `FeaturePaused` | `admin: Address`, `features: u32`, `paused: bool` | `set_paused` |
| `feat_unp_q` | `FeatureUnpauseQueued` | `admin: Address`, `op_id: u32`, `features: u32`, `eta_ledger: u32` | `queue_feature_unpause` |
| `feat_unp_ex` | `FeatureUnpauseExecuted` | `admin: Address`, `op_id: u32`, `features: u32` | `execute_feature_unpause` |
| `feat_unp_cx` | `FeatureUnpauseCancelled` | `admin: Address`, `op_id: u32`, `features: u32` | `cancel_feature_unpause` |

| `imported` | `ImportBatchImported` | `admin: Address`, `count: u32`, `snapshot_root: BytesN<32>` | `import_batch` |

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

### Referral rebates (#346)

- **New:** `ref_paid` is emitted by `claim_folder_ref` when a referral share is accrued to the
  referrer's claimable balance. `amount` is the referrer's share of the fee, in the fee token;
  the remainder stays with the treasury. `fee = treasury + referral` always holds, and the
  per-period cap may reduce `amount` below `fee * referral_bps / 10_000`.
- **Semantics:** self-referral (the referrer resolving to the same address as the owner) and
  referrers without an active Folder are rejected and emit nothing. When `referral_bps` is `0`
  no `ref_paid` is emitted.
- **Indexer:** on `ref_paid`, add `amount` to the referrer's accrued balance for the fee token
  (or re-read `get_referral_balance(referrer, token)`).

### Private portfolio access grants (#348)

- **New:** `grant` is emitted by `grant_access(owner, viewer, wrapped_key)` and `revoke` by
  `revoke_access(owner, viewer)`.
- **Privacy:** neither event carries the wrapped key. `grant` publishes only the byte length of
  the wrapped key (`wrapped_key_len`), never its contents; the ciphertext is readable only
  through `get_grant(owner, viewer)` by the owner and the viewer. Indexers must not attempt to
  reconstruct or cache the key from events.
- **Semantics:** grants are capped per owner and expire with their TTL; a revoked or expired
  grant makes `get_grant` return `None`. Revocation does not un-share content already
  downloaded; key rotation is the real revocation.

### Portfolio section Merkle root (#347)

- **New:** `port_root` is emitted by `update_portfolio_v2(owner, cid, root)` with the Merkle
  root over the canonical portfolio sections. `update_portfolio` does not emit it and leaves any
  existing root untouched.
- **Indexer:** cache `root` per owner and use it to verify `verify_section(owner, leaf, proof,
  index)` inclusion proofs off-chain; a root change invalidates previously issued proofs.

### Multi-token claim fees and oracle pricing (#345)

- **New:** `price_unit` is emitted by `set_pricing_unit` when the admin configures
  `PricingUnit::Usd { oracle, max_staleness_secs, max_deviation_bps }`. Clearing the pricing unit
  (falling back to fixed-token mode) emits `price_unit` with `oracle` set to the zero address.
- **New:** `pay_token` is emitted by `set_payment_token(token, decimals, allowed)` when a token
  is added to or removed from the payment allowlist.
- **Semantics:** `folder_cl.fee_paid` remains the exact amount transferred, now in the payment
  token chosen by the payer. Stale, deviating or zero oracle prices and decimal mismatches are
  rejected with dedicated errors and emit no `folder_cl`. A claim whose quoted amount exceeds the
  caller's `max_amount` slippage guard is rejected and emits nothing.
- **Indexer:** on `price_unit`, cache the oracle address and staleness/deviation bounds; on
  `pay_token`, update the allowlist and token decimals used to interpret `fee_paid`.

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

### Template metadata, categories and schema compatibility (#353)

`TemplateMeta { category: Symbol, tags: Vec<Symbol>, min_schema: u32, max_schema: u32 }` is stored
under a separate key (`TemplateMeta(template_id)`), so the `Template` record layout is unchanged.
`tags` holds at most 5 symbols; `min_schema <= max_schema` is enforced on write.

- **New:** `tmpl_meta` is emitted whenever the metadata record is written or replaced, by
  `set_template_meta` (admin) and by `approve_submission` (designer approval flow). Data is
  `template_id`, `category`, `tags`, `min_schema`, `max_schema` in that order. Indexers should
  cache `template_id → category, tags, min_schema, max_schema` and can serve
  `list_templates_by_category(category, start, limit)` from the on-chain per-category index
  without fetching IPFS metadata.
- **Semantics:** `mint_portfolio` and `set_user_template` reject a template whose
  `min_schema..=max_schema` range does not contain the portfolio's declared schema version, with
  `TemplateSchemaIncompatible`. A rejected mint or switch emits no `port_mint` / `tmpl_set`.
- **Index bounds:** the per-category index is bounded by `MAX_TEMPLATES_PER_CATEGORY` (256, the
  same cap as the template count). `list_templates_by_category` returns at most `limit` entries
  starting at `start`; `start` beyond the end returns an empty vec. The index is append-only and
  never reorders existing entries, so pagination cursors stay valid across new registrations.

### Admin quorum approvals (#354)

`admin_quorum` (default `1`) is the number of distinct current admins that must approve a queued
admin change before `execute_admin_change` succeeds. The proposer's queueing counts as the first
approval.

- **New:** `adm_ap` is emitted by `approve_admin_change(admin, op_id)` with data
  `admin: Address`, `op_id: u32`, `approvals: u32` (the running count of valid approvals after
  this one). Admin monitors should track `approvals` against `admin_quorum` and alert when a
  pending operation is close to executable.
- **Semantics:** approvals from admins who have since been removed are discounted and no longer
  count toward the quorum. Removing an admin that would make a pending operation's quorum
  unreachable fails with `AdminQuorumTooLow`. `execute_admin_change` requires
  `approvals >= admin_quorum` and the ETA ledger to have passed; otherwise it fails and emits no
  `adm_ex`.

### State import for contract migration (#356)

A fresh deployment can be seeded from a verifiable snapshot exported from the previous contract
ID. Import is only callable while the contract is in the `Importing` phase and is permanently
disabled by `finish_import()`.

- **New:** `imported` is emitted once per `import_batch(records)` call with data
  `admin: Address`, `count: u32` (number of records written in the batch), and
  `snapshot_root: BytesN<32>` (the Merkle root of the full snapshot, as recorded on-chain).
  `import_batch` writes records without fees and emits no other events.
- **Semantics:** after `finish_import()` the contract leaves the `Importing` phase and any further
  `import_batch` call fails; indexers should treat the `imported` events as the authoritative
  record of the imported state and reconcile them with the verification script's output.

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

### Prepaid rent horizon (#361)

- **New:** `ttl_ext` is emitted by `extend_owner_ttl_to(owner, ledgers)` with the owner and the
  requested `ttl_ledgers`. It is emitted only when the call succeeds; a request above
  `max_entry_ttl` fails with `InvalidTtl` and emits nothing.
- **New argument:** `claim_and_mint_v2(..., ttl_ledgers: Option<u32>)` accepts an optional
  horizon for the persistent entries written by the claim. `None` keeps the default horizon
  (~120 days); `Some(n)` is bounded by the network `max_entry_ttl` (~180 days). The emitted
  events are unchanged (`folder_cl`, then `port_mint`); the TTL is not part of the event data.
- **Semantics:** TTL is a rent prepayment, not ownership. Extending TTL never changes the
  `owner ↔ folder_name` mapping, the lease expiry, or the portfolio; it only keeps the storage
  entries alive longer. Indexers should not treat `ttl_ext` as a claim, renewal or transfer.
- **Fee previews:** `can_claim` previews report the claim fee only. The resource fee for the
  longer TTL is charged by the network and is not part of the preview; clients should read it
  from a transaction simulation (`simulateTransaction`) of the claim call.
- **Indexer:** on `ttl_ext`, optionally record the owner's last requested horizon for display.
  No identity or portfolio state changes.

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

### Batch moderation (#358)

`block_addresses`, `revoke_folders` and `flag_portfolios` apply a bounded batch of moderation
actions in a single transaction. Each batch is capped by a constant derived from measured CPU,
read and write limits (`MAX_BLOCK_BATCH`, `MAX_REVOKE_BATCH`, `MAX_FLAG_BATCH`); a batch larger
than the cap fails with `BatchTooLarge` before any write.

- **Atomic:** a batch is all-or-nothing. If any item fails validation (for example an unknown
  folder name or an owner without a portfolio), the whole call fails and emits **no** events —
  no per-item event and no summary event. Indexers never see a partially applied batch.
- **No-op items:** an item that would not change state (blocking an already-blocked address,
  revoking an already-revoked folder, flagging a portfolio to its current status) is accepted
  and counted in the summary `count` only when it produced a change. A batch consisting only of
  no-ops succeeds, emits no per-item events, and emits no summary event.
- **Events:** each effective item emits its existing per-item event (`blk_add`, `folder_rv` /
  `port_burn`, `port_flag`) in input order, followed by **one** summary event (`blk_batch`,
  `rev_batch`, `flag_batch`) carrying the number of effective items. Indexers can apply the
  per-item events as usual and use the summary event to reconcile the batch total; the summary
  event is emitted last so a decoder that only handles per-item events stays correct.
- **Admin log:** each batch appends a single admin log entry recording the admin, the entry
  point and the effective item count.

### Mutual connections (#359)

Connections are a two-sided, verifiable edge between two Folder owners. They are distinct from
attestations: a connection requires both sides to agree and either side can remove it.

- `request_connection(from, to_name, kind)` stores a pending request in temporary storage and
  emits `conn_req`. Pending requests expire after `CONNECTION_REQUEST_TTL_LEDGERS`; an expired
  request cannot be accepted and fails with `ConnectionRequestExpired`.
- `accept_connection(to, from_name)` requires a live pending request, writes
  `Connection(hash(min, max)) -> { kind, since }` and emits `conn_acc`. `since` is the ledger
  timestamp of acceptance.
- `remove_connection(either)` deletes the edge from either side and emits `conn_rm` with the
  caller as `remover`.
- **Cap:** each owner may hold at most `MAX_CONNECTIONS` (500) connections, tracked as a counter.
  Accepting beyond the cap fails with `ConnectionCapReached` and emits nothing.
- **Enumeration:** there is no on-chain enumeration getter beyond `is_connected(a, b)`.
  Enumerating an owner's graph is the indexer's job; build it from `conn_acc` / `conn_rm`.
- **Recovery and revoke:** connections follow recovery — `execute_recovery` re-keys the edges
  from `owner` to `new_owner` and emits `conn_rm` / `conn_acc` pairs as needed. `revoke_folder`
  removes every connection of the revoked owner and decrements the counterparties' counters.

### Per-feature circuit breakers (#360)

`Feature` is a bitflag set stored in instance storage. `set_paused(admin, features, paused)`
pauses or unpauses the listed features.

- **Asymmetric safety:** pausing is immediate and may be done by any admin. Unpausing goes
  through the admin timelock: `queue_feature_unpause` emits `feat_unp_q`, and
  `execute_feature_unpause` emits `feat_unp_ex` once the ETA ledger has passed. A queued unpause
  can be cancelled with `cancel_feature_unpause` (`feat_unp_cx`).
- **Events:** `feat_pause` carries the `features` bitmask and `paused: bool` (`true` = paused,
  `false` = unpaused). `feat_unp_q` / `feat_unp_ex` / `feat_unp_cx` carry the same bitmask and
  the `op_id` of the queued admin change.
- **Error:** a call to a paused feature fails with `FeaturePaused(feature)` (appended to
  `ContractError`) and emits no events.
- **Never pausable:** reads, `cancel_recovery`, `claim_royalties` and `extend_*_ttl` are never
  blocked by a breaker, so users can always exit. Pausing every feature does not affect them.
- **Indexer:** cache the paused bitmask from `feat_pause` / `feat_unp_ex` and surface it to the
  admin monitor so operators are alerted when a feature is paused.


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

### Changes in the parallel-execution storage layouts (#381, #382, #383)

These changes only move where data is stored on-chain; no event struct, topic or field order
changed, so `events.schema.json` is unchanged.

- **Token IDs (#381):** `mint_portfolio` no longer allocates from a shared sequential counter.
  Token IDs are derived from the owner address, so a mint writes only owner-scoped entries. The
  `token_id` in `port_mint` and `port_burn` is still a `u32` and is still unique per owner; it is
  no longer guaranteed to be dense or monotonically increasing across owners. Indexers must treat
  `token_id` as an opaque identifier and key token indexes by `(owner, token_id)`, not by
  assuming `token_id` order matches mint order. `tok_backfill` is unchanged and still reports the
  authoritative `token_id` for an owner.
- **Template usage (#381):** `TemplateUsage` is sharded per owner bucket and summed on read, so
  `get_template_usage` still returns the same total. `tmpl_set` semantics are unchanged: it is
  still emitted once per effective change and never for a no-op re-select. `folder_rv` still
  decrements the owner's template usage.
- **Text records (#382):** `set_record` / `get_records` may store records in a single bounded map
  entry per name. No event is emitted by record writes, so indexers are unaffected; the
  `records_removed` count on `folder_rv` is unchanged.
- **Portfolio CID history (#383):** the history may be stored as a ring buffer instead of a
  single vector. `get_portfolio_history(owner)` still returns the most recent 10 CIDs in order,
  and `port_mint` / `port_upd` payloads and gap detection via `previous_cid` are unchanged.

## Indexer handling

| Topic | Suggested backend action |
|---|---|
| `init` | Seed the admin set with `admin` |
| `adm_add` / `adm_rm` | Add / remove the admin from the admin set |
| `adm_q` | Record the pending admin change; for upgrades, store `wasm_hash` and fetch/verify the wasm before `eta_ledger` |
| `adm_ap` | Increment the pending change's approval count; alert when it reaches `admin_quorum` |
| `adm_ex` | Mark the pending change as executed |
| `adm_cx` | Mark the pending change as cancelled |
| `upgraded` | Record the new contract version (`old_version` → `new_wasm_hash`) |
| `folder_cl` | Upsert identity `owner ↔ folder_name` (a re-claim of an expired name replaces the previous owner); record `fee_paid` as the amount actually transferred |
| `claim_spon` | Record the sponsor of the claim |
| `folder_rn` | Update the Folder's lease expiry |
| `rec_init` / `rec_appr` / `rec_cxl` | Track or clear the pending recovery (for owner and guardian notifications) |
| `rec_esc` | Mark the pending recovery as escalated: it can no longer be cancelled by the owner key and executes at `eta_ledger` |
| `rec_cxl_ref` | Record a refused cancel attempt (the owner key tried to cancel an escalated recovery). Alert the owner and guardians; do not clear the pending recovery |
| `rec_exec` | Re-key the identity: move the Folder name, portfolio, template selection, guardians, moderation status and pending commit from `owner` to `new_owner`; folder-scoped records, payment address and expiry stay with the folder |
| `port_burn` | Delete the portfolio row for `owner` and drop the token ID from any token index; the token ID is never reused |
| `folder_rv` | Delete every record of `owner` and `folder_name` (name mapping, portfolio, template selection, text records, payment address, expiry, guardian config, pending claim commit, pending recovery) and mark the name as revoked. The boolean flags report whether a recovery was cancelled, template usage decremented and a token burned |
| `tmpl_reg` | Cache template `template_id → metadata_uri, creator` and fetch the metadata from IPFS |
| `tmpl_hash` | Cache `template_id → content_sha256`; hash the fetched metadata response bytes with SHA-256 and compare the lowercase hex digest with this value (or `get_template_hash`) before accepting the metadata |
| `tmpl_meta` | Cache `template_id → category, tags, min_schema, max_schema`; serve category listings from this cache instead of IPFS |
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
| `ttl_ext` | Optionally record the owner's requested storage horizon; no identity, lease or portfolio change |
| `ref_paid` | Add `amount` to the referrer's accrued referral balance for the fee token; reconcile with `get_referral_balance(referrer, token)` |
| `grant` | Record that `viewer` has an access grant for `owner` (store `wrapped_key_len` only; never expect the key in events) |
| `revoke` | Remove the `owner → viewer` grant from the cache |
| `port_root` | Cache the owner's portfolio section Merkle root; invalidate cached inclusion proofs |
| `price_unit` | Cache the SEP-40 oracle address and the staleness/deviation bounds; zero oracle means fixed-token mode |
| `pay_token` | Add (`allowed = true`) or remove (`allowed = false`) `token` from the payment allowlist and cache its `decimals` |

| `blk_batch` | Reconcile the batch total with the preceding `blk_add` events; record the admin log entry |
| `rev_batch` | Reconcile the batch total with the preceding `folder_rv` / `port_burn` events; record the admin log entry |
| `flag_batch` | Reconcile the batch total with the preceding `port_flag` events; record the admin log entry |
| `conn_req` | Record a pending connection request from `from` to `to_name` with `kind`; expire it after the request TTL |
| `conn_acc` | Insert the edge `from ↔ to` with `kind` and `since`; increment both owners' connection counters |
| `conn_rm` | Delete the edge `from ↔ to`; decrement both owners' connection counters |
| `feat_pause` | Update the cached paused feature bitmask (`paused = true` pauses, `false` unpauses) and alert the admin monitor |
| `feat_unp_q` | Record the pending unpause (`op_id`, `features`, `eta_ledger`) |
| `feat_unp_ex` | Mark the pending unpause executed and clear the bits from the paused mask |
| `feat_unp_cx` | Mark the pending unpause cancelled; the bits stay paused |

| `imported` | Record the imported batch (`count`, `snapshot_root`) and reconcile with the verification script output |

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

## Storage TTL and prepaid rent

Every persistent entry written by a claim is extended to a default horizon of roughly 120 days.
Users who want their Folder's storage to stay live longer can prepay a longer horizon:

- `claim_and_mint_v2(..., ttl_ledgers: Option<u32>)` sets the horizon for the entries written by
  the claim. `None` uses the default; `Some(n)` is bounded by the network `max_entry_ttl`
  (~180 days).
- `extend_owner_ttl_to(owner, ledgers)` extends an existing owner's entries to `ledgers` and
  emits `ttl_ext`. Requests above `max_entry_ttl` fail with `InvalidTtl`.

What a user is buying: TTL is **rent**, not ownership. Extending TTL keeps the contract's storage
entries alive so the record is not archived; it does not change who owns the name, when the lease
expires, or the portfolio. A longer TTL can be topped up again later, and the rent pool or keeper
can continue extending beyond the network maximum in successive calls.

The rent cost is a network resource fee, not a contract fee. `can_claim` previews report only the
claim fee; to show the total cost of a longer horizon, simulate the claim call
(`simulateTransaction`) and read the resource fee from the simulation result.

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
- A TTL request above the network `max_entry_ttl` is rejected with `InvalidTtl`; no `ttl_ext`
  event is emitted and no storage is extended.

## Batch moderation, connections and circuit breakers

### Batch moderation (#358)

A batch call is atomic: on any item failure the whole call reverts and **no** events are
emitted. Per-item events are emitted in input order, followed by a single summary event
(`blk_batch`, `rev_batch`, `flag_batch`) whose `count` is the number of effective items. Items
that are no-ops are accepted but not counted; a batch of only no-ops emits nothing. Each batch
appends one admin log entry.

### Connections (#359)

`conn_req` is a pending request and may expire; only `conn_acc` creates an edge. Edges are keyed
by `hash(min, max)` and are not enumerable on-chain — build the graph from `conn_acc` and
`conn_rm`. Each owner is capped at `MAX_CONNECTIONS` connections. Recovery re-keys edges to the
new owner and revocation removes them.

### Circuit breakers (#360)

`feat_pause` is the authoritative paused bitmask; unpausing is timelocked and reported by
`feat_unp_q` / `feat_unp_ex` / `feat_unp_cx`. Reads, `cancel_recovery`, `claim_royalties` and
`extend_*_ttl` are never pausable. A paused feature fails with `FeaturePaused(feature)` and
emits nothing.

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

## Test-time schema validation

Every event emitted by the test suite is validated against
[`events.schema.json`](../events.schema.json) (#375). The test environment collects all events
through `env.events().all()`; a test-only hook converts each event's `ScVal` topics and data to
JSON and checks it against the schema with a small embedded validator (no extra dependency).

A test fails when an emitted event:

- has an unknown topic (not listed in the schema),
- has a topic arity other than one `Symbol`,
- has fewer data fields than the schema requires,
- has a field of the wrong type, or
- has extra non-trailing fields (fields may only be appended, never inserted).

The suite also prints a **coverage report** listing schema topics that were never emitted by any
test, so gaps in test coverage are visible. The seeded-violation test swaps two fields of an
event and asserts that validation catches it, guarding the validator itself.

CI runs the same validation as part of `make check`, so any schema violation fails the build.

## Known limitations

- Events carry no schema version field ([#137](https://github.com/D-Indexer/Indexer-Contract/issues/137)).
- The topic list in this file and in README step 2 is checked by a test; adding an event
  requires updating both. The topics added for #345–#348 are `ref_paid`, `grant`, `revoke`,
  `port_root`, `price_unit` and `pay_token`.
- `owner` is in data rather than topics, so RPC topic filters can't select one owner's events.
  Filter by contract ID and route on `topics[0]` instead.


### Replay fold and property test (#368)

The event stream is folded by the `replay` library (`tools/replay`) and compared against contract
storage reads in `src/replay_property.rs`.

- `folder_cl` appends `expiry: Option<u64>` as its fourth field: `None` for a permanent claim,
  `Some(timestamp)` for a leased claim. Reclaiming a name clears or replaces the stored expiry to
  match the new claim.
- `commit` is emitted from the single `identity_map::commit_claim` path used by
  `commit_claim`, so the event is not duplicated. A successful claim, revocation or recovery
  cleanup removes the pending commitment; replayers should drop `owner` from the committed set on
  `folder_cl`, `folder_rv` and owner cleanup/re-key transitions.
- `revoke_folder` emits `rec_cxl` for an in-flight recovery (when present), then `port_burn` when
  a portfolio token existed, then `folder_rv`.
- `port_flag` carries the legacy numeric `flag` at field 2 and the typed `status` at field 4;
  `port_stat` carries that same status at field 2. `Visible` clears the moderation status.
- The fixed-seed property test runs in CI; the `Replay property` workflow also runs random seeds
  nightly. Override locally with `REPLAY_PROP_SEED` / `REPLAY_PROP_STEPS`.
