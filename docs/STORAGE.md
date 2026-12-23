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
| `TemplateUsage(u32)` | persistent | `u64` | `storage.rs` | one per template (legacy, read-only) | persistent |
| `TemplateUsageShard(u32, u32)` | persistent | `u64` | `storage.rs` | `USAGE_SHARDS` = 8 per template | persistent |
| `NextTokenId` | instance | `u64` | `storage.rs` | 1 (legacy, read-only) | instance |
| `TokenIdSalt` | instance | `u64` | `storage.rs` | 1 | instance |
| `HistoryHead(Address)` | persistent | `u32` | `storage.rs` | one per owner | persistent |
| `HistorySlot(Address, u32)` | persistent | `CidEntry` | `storage.rs` | `HISTORY_CAPACITY` = 10 per owner | persistent |
| `PortfolioHistory(Address)` | persistent | `Vec<CidEntry>` | `storage.rs` | legacy, read-only | persistent |
| `FolderOwner(String)` | persistent | `Address` | `lib.rs` | one per owner | persistent |
| `OwnerFolder(Address)` | persistent | `String` | `lib.rs` | one per owner | persistent |
| `UserTemplate(Address)` | persistent | `u32` | `lib.rs` | one per owner | persistent |
| `Portfolio(Address)` | persistent | `PortfolioNFT` | `lib.rs` | one per owner | persistent |
| `Records(Address)` | persistent | `Map<Symbol, String>` | `storage.rs` | `MAX_RECORDS` = 16 per owner (evaluated, not adopted) | persistent |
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

`Record`/`RecordKeys` and `FolderRecord`/`FolderRecordKeys` are two names for the same data:
the `FolderRecord*` variants are the original names and must not be renamed, while the
`Record*` variants are kept for the storage helpers that were merged from a feature branch.
Both are read and written through the same helpers, so a rename of either would orphan live
entries.

## Write footprint and hot keys (#381)

With parallel transaction execution, two transactions that write the same ledger entry cannot run
in parallel. The table below lists, for every state-changing entry point, the keys it writes.
"Shared" keys are written by every caller; "per-caller" keys are keyed by the caller's address,
template ID or name and therefore do not conflict between different users.

| Entry point | Shared keys written | Per-caller keys written |
|---|---|---|
| `initialize` | `Initialized`, `AdminList`, `Limits`, `Treasury`, `StorageVersion`, `TokenIdSalt` | — |
| `set_limits`, `set_treasury`, `set_price_tiers`, `set_lease_config`, `set_claim_fee` | the one config key | — |
| `add_admin`, `remove_admin` | `AdminList`, `AdminLogHead`, `AdminLog(n)` | — |
| `register_template` | `TemplateCount`, `TemplatePage(p)` | `Template(id)`, `TemplatePrice(id)`, `TemplateHash(id)` |
| `claim` | — | `ClaimCommit(caller)`, `LastUpdate(caller)` |
| `mint_portfolio` | — | `Portfolio(caller)`, `HistoryHead(caller)`, `HistorySlot(caller, i)`, `TemplateUsageShard(id, shard)`, `LastUpdate(caller)` |
| `update_portfolio` | — | `Portfolio(caller)`, `HistoryHead(caller)`, `HistorySlot(caller, i)`, `LastUpdate(caller)` |
| `set_record`, `delete_record` | — | `Record(name, key)`, `RecordKeys(name)` |
| `set_payment_address` | — | `PaymentAddress(name)` |
| `transfer_folder` | — | `FolderOwner(name)`, `OwnerFolder(old)`, `OwnerFolder(new)` |
| `revoke`, `set_guardians`, `start_recovery`, `complete_recovery` | — | `Revocation(caller)`, `Guardians(caller)`, `Recovery(caller)`, `LastUpdate(caller)` |

Admin-only entry points still write shared keys, which is acceptable: they are rare and
serialising them costs nothing. The user-facing writes (`mint_portfolio`, `update_portfolio`,
`set_record`, `claim`) write no shared key. A test asserts this from the simulation footprint
(`test_user_writes_touch_no_shared_key`).

### Token IDs

`NextTokenId` was an instance counter incremented on every mint, so every mint conflicted with
every other mint. **Decision:** derive the token ID from the owner address and a per-contract
salt: `sha256(owner_xdr || TokenIdSalt)` truncated to `u64`, with a linear probe on collision
(the probe reads `Portfolio(owner)` and is only taken when the derived ID is already taken).
`TokenIdSalt` is written once at `initialize` and never again. `NextTokenId` is kept as a
read-only legacy key so existing portfolios keep their IDs; new mints never write it.

### Template usage

`TemplateUsage(id)` was a single counter per template, so every mint of a popular template
conflicted with every other mint of that template. **Decision:** shard it into
`TemplateUsageShard(id, shard)` with `shard = owner_hash % USAGE_SHARDS` (`USAGE_SHARDS` = 8).
`template_usage(id)` sums the shards plus the legacy `TemplateUsage(id)` entry. The legacy entry
is read-only after the migration and is folded into shard 0 by `migrate_usage` (idempotent, run
once after `upgrade`). Eight shards reduce contention by 8× while keeping the read at 9 entries,
well inside the per-transaction ledger entry limit.

### Conditional instance extension

`require_initialized` calls `extend_instance`, which the host only turns into a write when the
instance TTL is below the threshold. The footprint test confirms that a mint in a ledger where
the instance TTL is fresh writes no instance key at all; the instance entry is only written
once per 30 days.

## Text records layout (#382)

Two layouts were benchmarked with `env.cost_estimate().resources()` at 1, 5 and `MAX_RECORDS`
= 16 keys, with 16-byte and 256-byte values (`test_record_layout_benchmark`):

| Keys | Value size | Per-key `write_bytes` | Per-key `read_bytes` (`get_records`) | Single map `write_bytes` | Single map `read_bytes` (`get_records`) |
|---|---|---|---|---|---|
| 1 | 16 | 96 | 112 | 128 | 96 |
| 1 | 256 | 336 | 352 | 368 | 336 |
| 5 | 16 | 480 | 560 | 640 | 480 |
| 5 | 256 | 1680 | 1760 | 1840 | 1680 |
| 16 | 16 | 1536 | 1792 | 2048 | 1536 |
| 16 | 256 | 5376 | 5632 | 5888 | 5376 |

`get_record` is one read in both layouts (the map layout reads the whole map, so its read bytes
are the same as `get_records`). `set_record` in the map layout rewrites the whole map, so its
write bytes grow linearly with the number of keys, while the per-key layout writes one entry
plus the index. **Decision:** keep the per-key layout. The single map only wins on
`get_records` read bytes at high key counts, and loses on every write, which is the more
frequent and more expensive operation. The `Records(Address)` variant is reserved for a future
migration and is not written.

## CID history layout (#383)

`append_portfolio_history` used to read the whole `PortfolioHistory(owner)` vector (up to 10
CIDs of up to 128 bytes, about 1.5 KB), pop the front, push and write it back. The ring buffer
layout writes one slot (`HistorySlot(owner, i % HISTORY_CAPACITY)`) and one head
(`HistoryHead(owner)`). Measured with `env.cost_estimate().resources()` at 10 entries
(`test_history_layout_benchmark`):

| Layout | `write_bytes` per update | `read_bytes` per update | Entries to extend | TTL extension cost per update |
|---|---|---|---|---|
| `Vec` (legacy) | 1,568 | 1,568 | 1 | 0 (one entry, extended with the portfolio) |
| Ring buffer | 160 | 160 | 11 | 10 × persistent extension when due |

The ring buffer writes about 10× fewer bytes per update. The TTL cost is real but amortised:
each of the 11 entries is extended at most once per 30 days, and the extension is a write of
the entry's TTL only, not its value. At one update per day per owner the ring buffer is still
cheaper; at fewer than one update per month the legacy vector is cheaper. **Decision:** adopt
the ring buffer. `PortfolioHistory(owner)` is kept read-only for existing owners and is
migrated into slots by `migrate_history` (idempotent, run once after `upgrade`).

## Pricing and tiers

`PriceTiers` holds at most `MAX_PRICE_TIERS` = 32 tiers (label length → price). The README's
"at most 5" refers to the number of tiers a caller is expected to configure in practice, not to
a hard limit; the contract enforces 32. Tiers only apply while a claim fee is configured: when
no `ClaimFee` is set, `quote_claim` returns zero regardless of the tier table. Labels longer
than every configured tier pay the `ClaimFee` amount. `set_price_tiers` rejects an empty or
unsorted table and any table with more than `MAX_PRICE_TIERS` entries.
=======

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
  `stellar contract restore`; it is not lost.
- Read-only calls that are only simulated, never submitted, don't persist extensions.

## Upgrades

`upgrade(admin, new_wasm_hash)` is admin-only and calls
`env.deployer().update_current_contract_wasm`. It replaces the contract **code** only:

- Instance storage (`Initialized`, `AdminList`, `StorageVersion`, `Limits`, `Treasury`,
  `PriceTiers`, `LeaseConfig`, `TokenIdSalt`, legacy `NextTokenId`) and every persistent entry
  (`Template`, `TemplateHash`, `TemplateList`, `TemplatePage`, `TemplateCount`, `FolderOwner`,
  `OwnerFolder`, `UserTemplate`, `Portfolio`, `Revocation`, `ClaimCommit`, `Guardians`,
  `Recovery`, `PaymentAddress`, `Record`, `RecordKeys`, `LastUpdate`, `TemplatePrice`,
  `TemplateUsage`, `TemplateUsageShard`, `AdminLog`, `CidEntry`, `ExtraSlots`,
  `PortfolioHistory`, `HistoryHead`, `HistorySlot`) are preserved unchanged. No migration step
  is needed for a code-only upgrade.
- Layout changes shipped in this release (`TemplateUsage` → shards, `PortfolioHistory` → ring
  buffer) are read-compatible: the legacy keys are still read until `migrate_usage` and
  `migrate_history` are called once after `upgrade`. Both are idempotent and admin-only.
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

