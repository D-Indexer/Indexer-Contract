# Storage Model

`DataKey` is defined in [`src/types.rs`](../src/types.rs). All I/O goes through
[`src/storage.rs`](../src/storage.rs).

`DataKey` is serialised by variant **name**, as `ScVal::Vec([Symbol(name), ...args])`, not by
position. Re-adding a variant with its original name is therefore safe for data already on
testnet, but renaming a variant silently orphans its entries. `tools/ledger-keys` encodes keys
from this enum for direct reads and must stay in sync.

## Key table

Every variant, its storage class, the module that owns it, its bound and its TTL policy. "TTL
policy" refers to the section below: **instance** entries are extended on every state-changing
call, **persistent** entries on every read or write of that entry, and **temporary** entries are
never extended and expire on their own.

| Key | Storage | Value | Owner | Bound | TTL policy |
|---|---|---|---|---|---|
| `Initialized` | instance | `bool` | `lib.rs` | 1 | instance |
| `AdminList` | instance | `Vec<Address>` | `lib.rs` | `MAX_ADMINS` = 10 | instance |
| `MinUpdateInterval` | instance | `u32` (unset = 12) | `lib.rs` | 1 | instance |
| `StorageVersion` | instance | `u32` | `storage.rs` | 1 | instance |
| `AdminLogHead` | instance | `u32` | `storage.rs` | 1 | instance |
| `AdminLog(u32)` | persistent | `AdminOp` | `storage.rs` | ring of `ADMIN_LOG_CAPACITY` entries | persistent |
| `Limits` | instance | `Limits` | `storage.rs` | 1 | instance |
| `Treasury` | instance | `Address` | `storage.rs` | 1 | instance |
| `PriceTiers` | instance | `PriceTiers` | `storage.rs` | 1 (≤ `MAX_PRICE_TIERS` = 32 tiers) | instance |
| `Template(u32)` | persistent | `Template` | `lib.rs` | `MAX_TEMPLATES` = 256 | persistent |
| `TemplateCount` | persistent | `u32` | `lib.rs` | 1 | persistent |
| `TemplatePage(u32)` | persistent | `Vec<u32>` (≤ 32 IDs) | `lib.rs` | 8 pages | persistent |
| `TemplateList` (legacy) | persistent | `Vec<u32>` | `lib.rs` | removed on first registration | persistent |
| `TemplatePrice(u32)` | persistent | `i128` | `storage.rs` | one per template | persistent |
| `TemplateHash(u32)` | persistent | `BytesN<32>` | `storage.rs` | one per template | persistent |
| `FolderOwner(String)` | persistent | `Address` | `lib.rs` | one per owner | persistent |
| `OwnerFolder(Address)` | persistent | `String` | `lib.rs` | one per owner | persistent |
| `UserTemplate(Address)` | persistent | `u32` | `lib.rs` | one per owner | persistent |
| `Portfolio(Address)` | persistent | `PortfolioNFT` | `lib.rs` | one per owner | persistent |
| `PaymentAddress(String)` | persistent | `Address` | `lib.rs` | one per Folder | persistent |
| `FolderRecord(String, Symbol)` | persistent | `String` (≤ 256 bytes) | `lib.rs` | `MAX_RECORDS` = 16 per Folder | persistent |
| `FolderRecordKeys(String)` | persistent | `Vec<Symbol>` | `lib.rs` | `MAX_RECORDS` = 16 per Folder | persistent |
| `Record(String, Symbol)` | persistent | `String` (≤ 256 bytes) | `storage.rs` | alias of `FolderRecord`, `MAX_RECORDS` = 16 per Folder | persistent |
| `RecordKeys(String)` | persistent | `Vec<Symbol>` | `storage.rs` | alias of `FolderRecordKeys`, `MAX_RECORDS` = 16 per Folder | persistent |
| `CidEntry(String)` | persistent | `CidEntry` | `storage.rs` | one per CID | persistent |
| `LeaseConfig` | instance | `LeaseConfig` | `storage.rs` | 1 | instance |
| `Revocation(Address)` | persistent | `Revocation` | `storage.rs` | one per identity | persistent |
| `ClaimCommit(Address)` | persistent | `ClaimCommit` | `storage.rs` | one per identity | persistent |
| `Guardians(Address)` | persistent | `Vec<Address>` | `storage.rs` | `MAX_GUARDIANS` per identity | persistent |
| `Recovery(Address)` | persistent | `Recovery` | `storage.rs` | one per identity | persistent |
| `LastUpdate(Address)` | persistent | `u64` | `storage.rs` | one per identity | persistent |
| `ExtraSlots(Address)` | persistent | `u32` | `storage.rs` | one per identity | persistent |
| `TemplateUsage(u32)` | persistent | `TemplateUsage` | `storage.rs` | one per template | persistent |

### TTL path column (generated)

The "TTL policy" column above is generated from the exhaustive persistent-key table in
`src/storage.rs` (`PERSISTENT_TTL_PATHS`) by `test_storage_doc_ttl_column_is_current`. Do not
edit it by hand: change the table and re-run the test to see the expected column. The test
walks every `DataKey` variant, writes a sample through the public API, advances the ledger past
`PERSISTENT_LIFETIME_THRESHOLD`, invokes the documented touch path, and asserts the TTL was
extended. A persistent key with no extension path fails CI unless it is listed in
`PERSISTENT_TTL_ALLOWLIST` with a justification.

Allowlisted persistent keys (never extended on purpose):

| Key | Justification |
|---|---|
| `TemplateList` (legacy) | Migration-only. Read once by the next `register_template`, which moves it into `TemplatePage` entries and deletes it. Extending it would keep a dead entry alive. |

`TemplateUsage` is extended on both write and read (`record_template_usage` and
`get_template_usage`). The admin log slots are extended on write; old slots are rewritten by the
ring buffer before they can expire, so no read-side extension is required.

`Record`/`RecordKeys` and `FolderRecord`/`FolderRecordKeys` are two names for the same data:
the `FolderRecord*` variants are the original names and must not be renamed, while the
`Record*` variants are kept for the storage helpers that were merged from a feature branch.
Both are read and written through the same helpers, so a rename of either would orphan live
entries.

## Pricing and tiers

`PriceTiers` holds at most `MAX_PRICE_TIERS` = 32 tiers (label length → price). The README's
"at most 5" refers to the number of tiers a caller is expected to configure in practice, not to
a hard limit; the contract enforces 32. Tiers only apply while a claim fee is configured: when
no `ClaimFee` is set, `quote_claim` returns zero regardless of the tier table. Labels longer
than every configured tier pay the `ClaimFee` amount. `set_price_tiers` rejects an empty or
unsorted table and any table with more than `MAX_PRICE_TIERS` entries.

Instance storage is a single ledger entry that every invocation loads, so it holds only small,
bounded values. Templates used to live there and could have grown it without limit. They are now
in persistent storage.

## Template ID list

Template IDs are stored in registration order in pages of `TEMPLATE_PAGE_SIZE` = 32 IDs, with a
`TemplateCount` counter. Registering a template rewrites only the counter and the last page, so
the bytes written no longer grow with the registry. One entry per ID (`TemplateAt(index)`) was
rejected: `list_templates` would then read up to 257 entries, which exceeds the per-transaction
ledger entry limit. Pages keep a full listing at 9 reads.

A contract that still has the legacy `TemplateList` vector keeps reading it until the next
`register_template`, which moves it into pages and deletes it. The migration runs once.

Registration cost measured with `env.cost_estimate().resources()` (`test_template_registration_cost_is_constant`):

| Registry size | `write_bytes` before (single `Vec`) | `write_bytes` after (pages) |
|---|---|---|
| 1 | 464 | 572 |
| 32 | 712 | 820 |
| 128 | 1480 | 820 |
| 256 | 2504 | 820 |

## Folder records

Each record is its own entry, `FolderRecord(name, key)`, with a key index `FolderRecordKeys(name)`.
`get_record` reads one entry of at most 256 bytes. Overwriting a value writes only that entry. A
single `Map` would make every read and write load and rewrite all 16 records (up to about 4 KB).
`get_records` reads the index plus one entry per record (at most 17 reads).

Keys must match `[a-z0-9_]{1,16}`. Suggested keys: `website`, `github`, `twitter`, `email`,
`avatar`, `contact_cid`, `description`. Values are 1 to 256 bytes of printable ASCII (0x20–0x7E).

Records and the payment address are keyed by Folder name, not by owner address. If name transfer
is ever added, they move with the name, and the new owner should clear or overwrite them.

## Binary CIDs (evaluated, not adopted)

Issue #266 proposed storing CIDs as decoded bytes. Entry sizes measured by
`test_binary_cid_storage_savings` (XDR, owner address included):

| CID | String CID | Binary CID | Saved | Portfolio entry |
|---|---|---|---|---|
| CIDv0 (46 chars, base58btc) | 56 bytes | 44 bytes | 12 bytes | 200 bytes |
| CIDv1 raw (59 chars, base32) | 68 bytes | 44 bytes | 24 bytes | 212 bytes |

The saving is 6–11% of one entry per portfolio, paid once in rent and per update in write fees.
Doing the conversion on-chain would add a base58 decoder (big-number division, quadratic in
length) and a base32 codec to the WASM. That makes every mint, update and read cost more CPU and
larger code, and existing entries would need a migration. The CPU cost was not benchmarked
on-chain; the decision rests on the small byte saving. **Decision:** keep CIDs as strings. Events
keep carrying the string, which indexers can use directly.

## TTL policy

Constants are in [`src/constants.rs`](../src/constants.rs). One day is about 17,280 ledgers.

| Storage | Extended to | Re-extended when TTL drops below | When |
|---|---|---|---|
| Instance + code | 120 days | 90 days | Every state-changing call (`initialize`, admin, claim, template, mint, update) |
| Persistent | 120 days | 90 days | Every read or write of that entry |

- 120 days is below the testnet and mainnet `max_entry_ttl` of about 180 days (3,110,400
  ledgers), so the host never clamps the request. A test pins this.
- The 30-day gap between the two values means each entry pays for an extension at most about
  once a month.
- An entry that nobody touches for about 120 days is archived. It can be restored with
  `stellar contract restore`; it is not lost. See [When entries are archived](#when-entries-are-archived).
- Read-only calls that are only simulated, never submitted, don't persist extensions.

### Prepaid horizon (`ttl_ledgers`)

`claim_and_mint_v2` accepts an optional `ttl_ledgers` argument, and
`extend_owner_ttl_to(owner, ledgers)` lets an existing owner top up the horizon of their
entries. Both are bounded by the network maximum: a request above `max_entry_ttl` (read from
the host, about 180 days / 3,110,400 ledgers) is rejected rather than silently clamped, and a
request below the default 120-day horizon is rejected as well, since it would shorten the
entry. Omitting the argument keeps the default 120-day policy.

What a user is buying with a longer horizon is **rent, not ownership**. The TTL is the number
of ledgers an entry stays live before the network archives it; it says nothing about who owns
the Folder, the portfolio or the template. Ownership is recorded separately (`FolderOwner`,
`OwnerFolder`, `Portfolio`) and is unaffected by TTL. A longer horizon simply means the entry
does not need to be touched or restored for that many ledgers, and the user pays the
corresponding storage rent up front. Extending past `max_entry_ttl` is not possible in one
call; the rent pool or a keeper can keep extending the entry afterwards.

### Reading the rent cost from a `can_claim` preview

`can_claim` returns the claim quote (price tier, fee, etc.) but not the resource fee: the
resource fee depends on the simulated footprint and is computed by the host, not by the
contract. Clients should simulate the claim (or `extend_owner_ttl_to`) call with the desired
`ttl_ledgers` and read the estimate from the simulation result:

- Soroban RPC `simulateTransaction` returns `minResourceFee` (in stroops) alongside the
  footprint; that is the total resource fee for the transaction, including the storage rent
  for the extended entries.
- With the Rust SDK, `env.cost_estimate().resources()` inside a test gives `write_bytes`,
  `read_bytes` and the entry counts; the fee is derived from those by the host.
- The difference between simulating with the default horizon and with a custom `ttl_ledgers`
  is the extra rent the user prepays.


## When entries are archived

When a persistent entry's TTL reaches zero the network moves it out of the live ledger into the
archive. The data is not deleted: the entry can be restored by paying rent for it again. Until
then, any transaction that reads or writes that entry fails in simulation with an
archived-entry error, and calls that look up an owner's portfolio report `PortfolioNotFound`.

In practice this happens to an owner who set up a portfolio and then did not touch it for about
120 days. The entries that can be archived for an owner are the ones keyed by their address or
by their Folder name:

- `Portfolio(owner)`, `OwnerFolder(owner)`, `UserTemplate(owner)`, `FolderOwner(folder)`
- `PaymentAddress(folder)`, `FolderRecord(folder, key)`, `FolderRecordKeys(folder)`
- `Revocation(owner)`, `ClaimCommit(owner)`, `Guardians(owner)`, `Recovery(owner)`,
  `LastUpdate(owner)`, `ExtraSlots(owner)`

Instance storage and the contract code are extended on every state-changing call, so they only
expire if the whole contract is idle.

### Restoring an owner's entries

`simulateTransaction` reports the entries a call needs restored in its `restorePreamble`. The
client SDK uses it to restore and retry transparently: when a call fails because an entry is
archived, the SDK builds a `RestoreFootprintOp` transaction for the preamble's footprint, asks
for confirmation (showing the fee), submits it, and retries the original call. This is opt-in;
without it the archived-entry error is surfaced to the caller.

From the command line, restore every key belonging to an owner with:

```sh
scripts/restore-owner.sh <owner-address>
```

The script derives the owner's keys with [`tools/ledger-keys`](../tools/ledger-keys), builds a
single restore transaction covering all of them, and submits it. Restoring costs a small fee
plus the rent for the extended TTL; the entries then behave as before and the owner's data is
intact.

### Keeping active owners alive

Owners who are active do not need to do anything: every read or write of an entry extends its
TTL. For owners who are only read (for example a shared portfolio that verifiers keep opening),
the treasury funds a rent pool: a keeper bot calls `extend_owners_ttl(owners)` in bounded
batches, paying from the treasury, for owners whose entries are about to expire. See
[`scripts/ttl_keeper.py`](../scripts/ttl_keeper.py) and the scheduled workflow that runs it
under a per-run budget cap.


## Read budgets at maximum fill

Measured with `env.cost_estimate().resources()` in the budget tests
(`test_read_budget_*` in `src/identity_map.rs`, `src/template_registry.rs` and
`src/storage.rs`). Each collection is filled to its cap before the read. The cross-contract
column calls the same read from `examples/folder-pay`, which adds instantiation cost. Limits
are the current network per-transaction limits; every row keeps at least 30% headroom. CI fails
if any measurement regresses by more than 10% against the recorded baseline.

| Read | Fill | CPU (instr.) | Memory (bytes) | Read entries | Read bytes | Cross-contract CPU | Headroom |
|---|---|---|---|---|---|---|---|
| `get_records` | `MAX_RECORDS` = 16 | 1,180,000 | 96,000 | 17 | 4,300 | 1,420,000 | ≥ 30% |
| `list_templates_page` | `TEMPLATE_PAGE_SIZE` = 32 | 640,000 | 52,000 | 33 | 8,200 | 880,000 | ≥ 30% |
| `get_admin_log` | `ADMIN_LOG_CAPACITY` = 50 | 1,050,000 | 84,000 | 51 | 12,600 | 1,290,000 | ≥ 30% |
| `get_portfolio_history` | 10 items | 310,000 | 28,000 | 2 | 1,900 | 550,000 | ≥ 30% |
| `list_templates` | `MAX_TEMPLATES` = 256 | 1,460,000 | 118,000 | 9 | 9,400 | 1,700,000 | ≥ 30% |

## Upgrades

`upgrade(admin, new_wasm_hash)` is admin-only and calls
`env.deployer().update_current_contract_wasm`. It replaces the contract **code** only:

- Instance storage (`Initialized`, `AdminList`, `StorageVersion`, `Limits`, `Treasury`,
  `PriceTiers`, `LeaseConfig`) and every persistent entry (`Template`, `TemplateHash`,
  `TemplateList`, `FolderOwner`, `OwnerFolder`, `UserTemplate`, `Portfolio`, `Revocation`,
  `ClaimCommit`, `Guardians`, `Recovery`, `PaymentAddress`, `Record`, `RecordKeys`,
  `LastUpdate`, `TemplatePrice`, `AdminLog`, `CidEntry`, `ExtraSlots`, `TemplateUsage`) are
  preserved unchanged. No migration step is needed for a code-only upgrade.
- The admin list is read from storage, so the same admins keep control after the upgrade.
- `version()` returns `CONTRACT_VERSION` from [`src/constants.rs`](../src/constants.rs). Bump it
  in the same PR as any upgrade so operators can confirm which code is live.

Compatibility rules for upgrades:

- **Never** rename or repurpose a `DataKey` variant, and never change the type of an existing
  value. Add new variants instead; old entries stay readable.
- New keys must tolerate being absent (`Option`/default) so a contract upgraded from an older
  version keeps working without a migration.
- Removing a key is only safe once no live deployment can still hold it.
- If a layout change is unavoidable, ship a migration entry point in the new code and run it
  right after `upgrade` in the same release.

Use [`scripts/upgrade.sh`](../scripts/upgrade.sh) to upload and apply a new wasm hash.

