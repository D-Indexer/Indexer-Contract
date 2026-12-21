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
| `folder_cl` | `FolderClaimed` | `owner: Address`, `folder_name: String`, `fee_paid: i128` | `claim_folder` |
| `claim_spon` | `ClaimSponsored` | `owner: Address`, `sponsor: Address`, `folder_name: String` | `claim_folder` (sponsored) |
| `folder_rn` | `FolderRenewed` | `owner: Address`, `folder_name: String`, `expires_at: u64` | `renew_folder` |
| `folder_rev` | `FolderRevoked` | `admin: Address`, `owner: Address`, `folder_name: String` | `revoke_folder` |
| `rec_init` | `RecoveryInitiated` | `owner: Address`, `guardian: Address`, `new_owner: Address`, `eta_ledger: u32` | `initiate_recovery` |
| `rec_appr` | `RecoveryApproved` | `guardian: Address`, `owner: Address`, `new_owner: Address` | `approve_recovery` |
| `rec_cancel` | `RecoveryCancelled` | `owner: Address`, `new_owner: Address` | `cancel_recovery` |
| `rec_exec` | `RecoveryExecuted` | `owner: Address`, `new_owner: Address` | `execute_recovery` |
| `tmpl_reg` | `TemplateRegistered` | `template_id: u32`, `metadata_uri: String`, `creator: Address` | `register_template`, `register_template_with_hash` |
| `tmpl_hash` | `TemplateHashRegistered` | `template_id: u32`, `content_sha256: BytesN<32>` | `register_template_with_hash` |
| `tmpl_set` | `TemplateAssigned` | `owner: Address`, `template_id: u32` | `set_user_template` |
| `tmpl_price` | `TemplatePriceSet` | `admin: Address`, `template_id: u32`, `price: i128`, `token: Address` | `set_template_price` |
| `port_mint` | `PortfolioMinted` | `owner: Address`, `template_id: u32`, `ipfs_cid: String` | `mint_portfolio`, `claim_and_mint` |
| `port_upd` | `PortfolioUpdated` | `owner: Address`, `ipfs_cid: String`, `previous_cid: String` | `update_portfolio` |
| `fee_set` | `ClaimFeeSet` | `admin: Address`, `token: Address`, `amount: i128`, `treasury: Address` | `set_claim_fee` |
| `withdraw` | `Withdrawn` | `admin: Address`, `token: Address`, `to: Address`, `amount: i128` | `withdraw` |
| `blk_add` | `AddressBlocked` | `admin: Address`, `address: Address`, `reason_code: u32` | `block_address` |
| `blk_rm` | `AddressUnblocked` | `admin: Address`, `address: Address` | `unblock_address` |
| `port_flag` | `PortfolioFlagSet` | `admin: Address`, `owner: Address`, `flag: u32`, `reason_code: u32` | `set_portfolio_flag` |
| `tmpl_sub` | `TemplateSubmitted` | `submission_id: u32`, `designer: Address`, `metadata_uri: String` | `submit_template` |
| `tmpl_appr` | `TemplateSubmissionApproved` | `admin: Address`, `submission_id: u32`, `template_id: u32` | `approve_submission` |
| `tmpl_rej` | `TemplateSubmissionRejected` | `admin: Address`, `submission_id: u32`, `reason_code: u32` | `reject_submission` |
| `port_burn` | `PortfolioBurned` | `owner: Address`, `token_id: u32` | `revoke_folder` |
| `folder_rv` | `FolderRevoked` | `admin: Address`, `owner: Address`, `folder_name: String`, `token_id: u32`, `template_id: u32`, `recovery_cancelled: bool`, `records_removed: u32` | `revoke_folder` |
| `rec_esc` | `RecoveryEscalated` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32`, `eta_ledger: u32` | `approve_recovery` |
| `rec_cxl_ref` | `RecoveryCancelRefused` | `owner: Address`, `new_owner: Address`, `approvals: u32`, `override_threshold: u32` | `cancel_recovery` |
| `migrated` | `Migrated` | `admin: Address`, `from_version: u32`, `to_version: u32` | `migrate` |
| `tok_backfill` | `TokenIdBackfilled` | `admin: Address`, `owner: Address`, `token_id: u32` | `backfill_token_id` |
=======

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

## Indexer handling

| Topic | Suggested backend action |
|---|---|
| `init` | Seed the admin set with `admin` |
| `adm_add` / `adm_rm` | Add / remove the admin from the admin set |
| `adm_q` | Record the pending admin change; for upgrades, store `wasm_hash` and fetch/verify the wasm before `eta_ledger` |
| `adm_ex` | Mark the pending change as executed |
| `adm_cx` | Mark the pending change as cancelled |
| `upgraded` | Record the new contract version (`old_version` → `new_wasm_hash`) |
| `folder_cl` | Upsert identity `owner ↔ folder_name` (a re-claim of an expired name replaces the previous owner) |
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
| `port_mint` | Insert the portfolio (`owner`, `template_id`, `ipfs_cid`) and set the owner's template |
| `port_upd` | Update the portfolio's `ipfs_cid`; use `previous_cid` to detect gaps (see below) |
| `migrated` | Record the contract state version (`from_version → to_version`) |
| `tok_backfill` | Set the owner's `token_id` to the backfilled value |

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

`PortfolioFlag(owner)` is the authoritative on-chain moderation signal:

- `0` means no flag. The key is removed.
- `1` means hidden. Frontends should hide the portfolio content and do not delete its record.
- `2` means under review. Frontends should keep it visible only when their review policy allows
  it, and backends should retain the portfolio row for audit and recovery.

The backend should consume `port_flag` by setting `get_portfolio_flag(owner)` semantics:
`(admin, owner, flag, reason_code)`. An owner `update_portfolio` must not clear an existing flag.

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

## Known limitations

- Events carry no schema version field ([#137](https://github.com/D-Indexer/Indexer-Contract/issues/137)).
- The topic list in this file and in README step 2 is checked by a test; adding an event
  requires updating both.
- `owner` is in data rather than topics, so RPC topic filters can't select one owner's events.
  Filter by contract ID and route on `topics[0]` instead.
