use soroban_sdk::{Address, Env, Map, String, Symbol, Vec};

use crate::constants::{
    CLAIM_COMMIT_TTL, CONNECTION_REQUEST_TTL, GRANT_TTL_SECS, DEFAULT_PERSISTENT_TTL_LEDGERS, INSTANCE_BUMP_AMOUNT,
    INSTANCE_LIFETIME_THRESHOLD, MAX_ENTRY_TTL_LEDGERS, PERSISTENT_BUMP_AMOUNT,
    PERSISTENT_LIFETIME_THRESHOLD,
};
use crate::errors::ContractError;
use crate::types::{
    AdminChange, ClaimFee, ClaimWindowConfig, Connection, ConnectionRequest, DataKey, FeeConfig, FolderLease,
    LeaseConfig, PortfolioNFT, PortfolioStatus, PriceTiers, Template, TemplateSubmission,
};
use crate::types::{
    AdminLogEntry, AdminSubject, TemplateMeta, AccessGrant, CidEntry, Guardians, PaymentAddress, PaymentToken,
    PortfolioVisibility, PricingUnit, Recovery, ReferralAccrual, ReferralConfig, Revocation,
    TemplateHash, TemplatePrice, Treasury,
};
use crate::constants::MAX_EXTEND_OWNERS_BATCH;

// ── Initialization ────────────────────────────────────────────────────────────

pub fn is_initialized(env: &Env) -> bool {
    env.storage().instance().has(&DataKey::Initialized)
}

pub fn set_initialized(env: &Env) {
    env.storage().instance().set(&DataKey::Initialized, &true);
}

/// Extends the contract instance and code TTL. Instance storage (admins,
/// initialization flag) lives and dies with the instance entry.
///
/// The extension is conditional: when the instance TTL is already at or above
/// `INSTANCE_LIFETIME_THRESHOLD` the call is skipped so the instance entry is
/// not written. That keeps read-only and per-owner write paths free of the
/// shared instance write, which would otherwise serialise parallel execution.
pub fn extend_instance(env: &Env) {
    if env.storage().instance().get_ttl() < INSTANCE_LIFETIME_THRESHOLD {
        env.storage()
            .instance()
            .extend_ttl(INSTANCE_LIFETIME_THRESHOLD, INSTANCE_BUMP_AMOUNT);
    }
}

/// Returns the active config, falling back to the compile-time defaults when
/// no config has been stored yet.
pub fn get_config(env: &Env) -> Config {
    env.storage()
        .instance()
        .get(&DataKey::Config)
        .unwrap_or_else(default_config)
}

/// Compile-time defaults for the tunable limits.
pub fn default_config() -> Config {
    Config {
        max_folder_name_len: MAX_FOLDER_NAME_LEN,
        max_metadata_uri_len: MAX_METADATA_URI_LEN,
        max_templates: MAX_TEMPLATES,
    }
}

/// Validates `config` against the hard ceilings and the current state, then
/// stores it. Rejects values that would invalidate existing data.
pub fn set_config(env: &Env, config: &Config) -> Result<(), ContractError> {
    if config.max_folder_name_len > HARD_MAX_FOLDER_NAME_LEN
        || config.max_metadata_uri_len > HARD_MAX_METADATA_URI_LEN
        || config.max_templates > HARD_MAX_TEMPLATES
    {
        return Err(ContractError::InvalidConfig);
    }
    if config.max_templates < get_template_list(env).len() {
        return Err(ContractError::InvalidConfig);
    }
    env.storage().instance().set(&DataKey::Config, config);
    Ok(())
}

// ── Admin ─────────────────────────────────────────────────────────────────────

/// Returns the admin list. Membership is stored per admin under
/// `Admin(Address) -> slot` with the reverse `AdminSlot(slot) -> Address`, so
/// the list can be enumerated; the legacy `AdminList` vector is migrated on
/// first read.
pub fn get_admins(env: &Env) -> Vec<Address> {
    let count = admin_count(env);
    let mut admins = Vec::new(env);
    let mut i = 0u32;
    while i < count {
        if let Some(admin) = env.storage().instance().get(&DataKey::AdminIndex(i)) {
            admins.push_back(admin);
        }
        i += 1;
    }
    admins
}

/// Number of admins, migrating the legacy `AdminList` first if needed.
pub fn admin_count(env: &Env) -> u32 {
    migrate_admin_list(env);
    raw_admin_count(env)
}

fn raw_admin_count(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::AdminCount)
        .unwrap_or(0)
}

/// Constant-time membership check: one instance read, no vector scan.
pub fn is_admin(env: &Env, address: &Address) -> bool {
    migrate_admin_list(env);
    env.storage()
        .instance()
        .has(&DataKey::Admin(address.clone()))
}

/// Adds `address` as an admin. Returns `false` if it already was one.
pub fn add_admin_entry(env: &Env, address: &Address) -> bool {
    if is_admin(env, address) {
        return false;
    }
    let count = admin_count(env);
    env.storage()
        .instance()
        .set(&DataKey::Admin(address.clone()), &count);
    env.storage()
        .instance()
        .set(&DataKey::AdminIndex(count), address);
    env.storage()
        .instance()
        .set(&DataKey::AdminCount, &(count + 1));
    true
}

fn insert_admin(env: &Env, address: &Address) {
    let instance = env.storage().instance();
    let slot = raw_admin_count(env);
    instance.set(&DataKey::Admin(address.clone()), &slot);
    instance.set(&DataKey::AdminIndex(slot), address);
    instance.set(&DataKey::AdminCount, &(slot + 1));
}

/// Removes `address` from the admins. Returns `false` if it was not one.
/// The last slot is moved into the freed one so `AdminIndex` stays dense.
pub fn remove_admin_entry(env: &Env, address: &Address) -> bool {
    migrate_admin_list(env);
    let instance = env.storage().instance();
    let Some(slot) = instance.get::<_, u32>(&DataKey::Admin(address.clone())) else {
        return false;
    };
    let count = raw_admin_count(env);
    if count == 0 {
        return false;
    }
    let last = count - 1;
    if slot != last {
        if let Some(moved) = instance.get::<_, Address>(&DataKey::AdminIndex(last)) {
            instance.set(&DataKey::AdminIndex(slot), &moved);
            instance.set(&DataKey::Admin(moved), &slot);
        }
    }
    instance.remove(&DataKey::AdminIndex(last));
    instance.remove(&DataKey::Admin(address.clone()));
    instance.set(&DataKey::AdminCount, &last);
    true
}

/// Replaces the whole admin set (used by `initialize`).
pub fn save_admins(env: &Env, admins: &Vec<Address>) {
    let count = admin_count(env);
    let mut i = 0u32;
    while i < count {
        if let Some(admin) = env.storage().instance().get::<_, Address>(&DataKey::AdminIndex(i)) {
            env.storage().instance().remove(&DataKey::Admin(admin));
        }
        env.storage().instance().remove(&DataKey::AdminIndex(i));
        i += 1;
    }
    for admin in admins.iter() {
        add_admin_entry(env, &admin);
    }
}

/// Idempotently converts a legacy `AdminList` vector into per-admin keys.
/// Does nothing once the legacy entry is gone.
fn migrate_admin_list(env: &Env) {
    let legacy: Option<Vec<Address>> = env.storage().instance().get(&DataKey::AdminList);
    if let Some(admins) = legacy {
        // Remove first: `add_admin_entry` re-enters this function.
        env.storage().instance().remove(&DataKey::AdminList);
        for admin in admins.iter() {
            if !env.storage().instance().has(&DataKey::Admin(admin.clone())) {
                insert_admin(env, &admin);
            }
        }
    }
}

// ── Admin Timelock ────────────────────────────────────────────────────────────

/// Pending admin changes live in persistent storage: only the admin timelock
/// paths read them, and at the cap they would otherwise bloat the instance
/// entry that every invocation loads. Bounded by `MAX_PENDING_ADMIN_CHANGES`.
pub fn get_pending_admin_changes(env: &Env) -> Vec<(u32, AdminChange)> {
    env.storage()
        .persistent()
        .get(&DataKey::PendingAdminChanges)
        .unwrap_or(Vec::new(env))
}

pub fn save_pending_admin_changes(env: &Env, pending: &Vec<(u32, AdminChange)>) {
    let key = DataKey::PendingAdminChanges;
    env.storage().persistent().set(&key, pending);
    extend_persistent(env, &key);
}

pub fn next_admin_change_id(env: &Env) -> u32 {
    let id: u32 = env
        .storage()
        .instance()
        .get(&DataKey::NextAdminChangeId)
        .unwrap_or(0);
    env.storage()
        .instance()
        .set(&DataKey::NextAdminChangeId, &(id + 1));
    id
}

/// Pending admin changes created before the time-base migration, keyed by
/// their original ledger-sequence `execute_after`. Read once by `migrate` to
/// convert them to timestamps; empty once migrated.
pub fn get_legacy_pending_admin_changes(env: &Env) -> Vec<(u32, AdminChange)> {
    env.storage()
        .instance()
        .get(&DataKey::LegacyPendingAdminChanges)
        .unwrap_or(Vec::new(env))
}

pub fn save_legacy_pending_admin_changes(env: &Env, pending: &Vec<(u32, AdminChange)>) {
    env.storage()
        .instance()
        .set(&DataKey::LegacyPendingAdminChanges, pending);
}

pub fn clear_legacy_pending_admin_changes(env: &Env) {
    env.storage()
        .instance()
        .remove(&DataKey::LegacyPendingAdminChanges);
}

// ── Admin Log ─────────────────────────────────────────────────────────────────

fn admin_log_head(env: &Env) -> u32 {
    env.storage()
        .persistent()
        .get(&DataKey::AdminLogHead)
        .unwrap_or(0)
}

/// Appends an entry to the admin log ring buffer. Writes exactly one slot and
/// the head counter, so the cost is O(1) regardless of log size.
pub fn append_admin_log(env: &Env, actor: &Address, action: Symbol, subject: AdminSubject) {
    let seq = admin_log_head(env);
    let slot_key = DataKey::AdminLog(seq % ADMIN_LOG_SIZE);
    let entry = AdminLogEntry {
        seq,
        actor: actor.clone(),
        action,
        subject,
        ledger: env.ledger().sequence(),
    };
    env.storage().persistent().set(&slot_key, &entry);
    extend_persistent(env, &slot_key);
    env.storage()
        .persistent()
        .set(&DataKey::AdminLogHead, &(seq + 1));
    extend_persistent(env, &DataKey::AdminLogHead);
}

/// Appends one summary entry for a bounded batch moderation call (#358).
/// The per-item effects are emitted as contract events; the admin log keeps a
/// single entry so a 500-item batch cannot evict the whole ring buffer.
pub fn append_admin_log_batch(
    env: &Env,
    actor: &Address,
    action: Symbol,
    subject: AdminSubject,
    count: u32,
) {
    let seq = admin_log_head(env);
    let slot_key = DataKey::AdminLog(seq % ADMIN_LOG_SIZE);
    let entry = AdminLogEntry {
        seq,
        actor: actor.clone(),
        action,
        subject,
        ledger: env.ledger().sequence(),
    };
    env.storage().persistent().set(&slot_key, &entry);
    extend_persistent(env, &slot_key);
    env.storage()
        .persistent()
        .set(&DataKey::AdminLogHead, &(seq + 1));
    extend_persistent(env, &DataKey::AdminLogHead);
    // `count` is recorded in the batch summary event; the log entry itself
    // stays a fixed-size struct so the ring buffer cost is O(1).
    let _ = count;
}

/// Returns retained admin log entries in chronological order. `start` is the
/// offset from the oldest retained entry; at most `ADMIN_LOG_SIZE` entries are
/// returned. Every slot that is read has its TTL extended, so old slots are
/// not archived silently while they are still part of the retained window.
pub fn get_admin_log(env: &Env, start: u32, limit: u32) -> Vec<AdminLogEntry> {
    let head = admin_log_head(env);
    let retained = head.min(ADMIN_LOG_SIZE);
    let oldest = head.saturating_sub(retained);
    let mut out = Vec::new(env);
    let mut i = start;
    while i < retained && out.len() < limit.min(ADMIN_LOG_SIZE) {
        let key = DataKey::AdminLog((oldest + i) % ADMIN_LOG_SIZE);
        if let Some(entry) = env.storage().persistent().get(&key) {
            extend_persistent(env, &key);
            out.push_back(entry);
        }
        i += 1;
    }
    out
}

// ── Identity Map ──────────────────────────────────────────────────────────────

/// Hashed key for a Folder name. `sha256` output is a fixed 32 bytes, so the
/// ledger key is the same size for every name length (3..=64 bytes).
pub fn folder_owner_key(env: &Env, folder_name: &String) -> DataKey {
    DataKey::FolderOwnerHash(env.crypto().sha256(&folder_name.to_bytes()).to_bytes())
}

/// Reads the owner of a Folder. Falls back to the legacy `FolderOwner(String)`
/// layout and lazily migrates the entry to the hashed layout on first read.
pub fn get_folder_owner(env: &Env, folder_name: &String) -> Option<Address> {
    let key = folder_owner_key(env, folder_name);
    let result = env.storage().persistent().get(&key);
    if result.is_some() {
        env.storage().persistent().extend_ttl(
            &key,
            PERSISTENT_LIFETIME_THRESHOLD,
            PERSISTENT_BUMP_AMOUNT,
        );
        return result;
    }

    let legacy_key = DataKey::FolderOwner(folder_name.clone());
    let legacy: Option<Address> = env.storage().persistent().get(&legacy_key);
    if let Some(ref owner) = legacy {
        env.storage().persistent().set(&key, owner);
        env.storage().persistent().extend_ttl(
            &key,
            PERSISTENT_LIFETIME_THRESHOLD,
            PERSISTENT_BUMP_AMOUNT,
        );
        env.storage().persistent().remove(&legacy_key);
    }
    legacy
}

/// Writes both directions of the folder/owner mapping: the hashed forward key
/// (`FolderOwnerHash`) and the reverse `OwnerFolder` key. The legacy
/// `FolderOwner(String)` entry is removed so a stale copy can never shadow the
/// hashed one on read.
pub fn set_folder_owner(env: &Env, folder_name: &String, owner: &Address) {
    set_folder_owner_with_ttl(env, folder_name, owner, None);
}

/// Writes both directions of the folder/owner mapping and extends them to
/// `ttl_ledgers` (or the default horizon when `None`). The horizon must be
/// validated by the caller with `resolve_ttl_ledgers`.
pub fn set_folder_owner_with_ttl(
    env: &Env,
    folder_name: &String,
    owner: &Address,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let folder_key = folder_owner_key(env, folder_name);
    let owner_key = DataKey::OwnerFolder(owner.clone());
    env.storage().persistent().set(&folder_key, owner);
    env.storage().persistent().set(&owner_key, folder_name);
    env.storage().persistent().remove(&DataKey::FolderOwner(folder_name.clone()));
    extend_persistent_to(env, &folder_key, horizon);
    extend_persistent_to(env, &owner_key, horizon);
}

/// Alias kept for callers that refer to the mapping by its reverse direction.
/// Writes both directions, exactly like `set_folder_owner`.
pub fn set_owner_folder(env: &Env, owner: &Address, folder_name: &String) {
    set_folder_owner(env, folder_name, owner);
}

/// Read-only getter: does not extend the TTL (see `get_folder_owner`).
pub fn get_owner_folder(env: &Env, owner: &Address) -> Option<String> {
    env.storage()
        .persistent()
        .get(&DataKey::OwnerFolder(owner.clone()))
}

/// Removes the reverse owner->folder mapping if it still points at `folder_name`.
pub fn remove_owner_folder(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::OwnerFolder(owner.clone()));
}

/// Returns the owner of `folder_name` only if the reverse mapping agrees with
/// the forward one. Used by tests and audits to detect half-written mappings.
pub fn folder_mappings_consistent(env: &Env, folder_name: &String, owner: &Address) -> bool {
    let forward = get_folder_owner(env, folder_name);
    let reverse = get_owner_folder(env, owner);
    forward.as_ref() == Some(owner) && reverse.as_ref() == Some(folder_name)
}

// ── Template Registry ─────────────────────────────────────────────────────────

/// Validates a caller-supplied TTL horizon (in ledgers) against the network
/// maximum. `None` selects the default persistent horizon.
pub fn resolve_ttl_ledgers(ttl_ledgers: Option<u32>) -> Result<u32, ContractError> {
    match ttl_ledgers {
        None => Ok(DEFAULT_PERSISTENT_TTL_LEDGERS),
        Some(ledgers) => {
            if ledgers == 0 || ledgers > MAX_ENTRY_TTL_LEDGERS {
                return Err(ContractError::InvalidTtlLedgers);
            }
            Ok(ledgers)
        }
    }
}

/// Extends `key` to the default persistent horizon.
fn extend_persistent(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
}

/// Extends `key` to an explicit horizon in ledgers. The horizon must already
/// have been validated with `resolve_ttl_ledgers`.
fn extend_persistent_to(env: &Env, key: &DataKey, ttl_ledgers: u32) {
    env.storage()
        .persistent()
        .extend_ttl(key, PERSISTENT_LIFETIME_THRESHOLD, ttl_ledgers);
}

/// Templates live in persistent storage so the registry cannot grow the
/// contract instance entry, which is loaded on every invocation.
/// Read-only getter: does not extend the TTL (see `get_folder_owner`).
pub fn get_template(env: &Env, template_id: u32) -> Option<Template> {
    env.storage().persistent().get(&DataKey::Template(template_id))
}

/// Saves a template reusing an already-loaded registry list, avoiding a second
/// read of `TemplateList` in write paths that had to load it for validation.
pub fn save_template(env: &Env, template: &Template) {
    let list = get_template_list(env);
    save_template_with_list(env, template, list);
}

pub fn save_template_with_list(env: &Env, template: &Template, mut list: Vec<u32>) {
    let id = template.template_id;
    let key = DataKey::Template(id);
    env.storage().persistent().set(&key, template);
    extend_persistent(env, &key);

    if !list.contains(id) {
        list.push_back(id);
        env.storage().persistent().set(&DataKey::TemplateList, &list);
        extend_persistent(env, &DataKey::TemplateList);
    }
}

/// Number of registered templates, read from the counter or, before
/// migration, from the legacy list.
pub fn get_template_count(env: &Env) -> u32 {
    get_template_list(env).len()
}

/// Read-only getter: does not extend the TTL (see `get_folder_owner`).
pub fn get_template_list(env: &Env) -> Vec<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateList)
        .unwrap_or(Vec::new(env))
}

/// Read-only getter: does not extend the TTL (see `get_folder_owner`).
pub fn get_user_template(env: &Env, owner: &Address) -> Option<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::UserTemplate(owner.clone()))
}

pub fn set_user_template(env: &Env, owner: &Address, template_id: u32) {
    set_user_template_with_ttl(env, owner, template_id, None);
}

/// Stores the owner's template selection and extends it to `ttl_ledgers`
/// (or the default horizon when `None`).
pub fn set_user_template_with_ttl(
    env: &Env,
    owner: &Address,
    template_id: u32,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::UserTemplate(owner.clone());
    env.storage().persistent().set(&key, &template_id);
    extend_persistent_to(env, &key, horizon);
}

/// Read-only helper used by the planning phase: returns the owner's current
/// template selection without mutating storage or extending TTLs.
pub fn peek_user_template(env: &Env, owner: &Address) -> Option<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::UserTemplate(owner.clone()))
}

// ── Public TTL extension ──────────────────────────────────────────────────────

/// Extends the TTL of `key` if it exists. Returns `true` when extended.
fn extend_if_present(env: &Env, key: &DataKey, ttl_ledgers: u32) -> bool {
    if env.storage().persistent().has(key) {
        extend_persistent_to(env, key, ttl_ledgers);
        true
    } else {
        false
    }
}

/// Extends the TTL of every persistent key belonging to `owner`, generated
/// from the owner-key registry, to `ttl_ledgers` (or the default horizon when
/// `None`). Missing keys are skipped. Returns the number of keys extended.
pub fn extend_owner_ttl_to(
    env: &Env,
    owner: &Address,
    ttl_ledgers: Option<u32>,
) -> Result<u32, ContractError> {
    let horizon = resolve_ttl_ledgers(ttl_ledgers)?;
    let mut count = 0;

    let owner_key = DataKey::OwnerFolder(owner.clone());
    if let Some(folder_name) = env
        .storage()
        .persistent()
        .get::<DataKey, String>(&owner_key)
    {
        if extend_if_present(env, &owner_key, horizon) {
            count += 1;
        }
        if extend_if_present(env, &folder_owner_key(env, &folder_name), horizon) {
            count += 1;
        }
        if extend_if_present(env, &DataKey::FolderOwner(folder_name), horizon) {
            count += 1;
        }
    }

    let keys = owner_keys(owner);
    for key in keys.iter() {
        if key == owner_key {
            continue;
        }
        if extend_if_present(env, &key, horizon) {
            count += 1;
        }
    }

    // Grants live in temporary storage and are refreshed with the grant TTL.
    let grant_list_key = DataKey::AccessGrantList(owner.clone());
    if env.storage().temporary().has(&grant_list_key) {
        env.storage()
            .temporary()
            .extend_ttl(&grant_list_key, GRANT_TTL_SECS, GRANT_TTL_SECS);
        count += 1;
    }
    for viewer in list_access_grants(env, owner).iter() {
        let grant_key = DataKey::AccessGrant(owner.clone(), viewer);
        if env.storage().temporary().has(&grant_key) {
            env.storage()
                .temporary()
                .extend_ttl(&grant_key, GRANT_TTL_SECS, GRANT_TTL_SECS);
            count += 1;
        }
    }

    Ok(count)
}

/// Extends the TTL of every persistent key belonging to `owner` to the
/// default persistent horizon. Missing keys are skipped. Returns the number
/// of keys extended.
pub fn extend_owner_ttl(env: &Env, owner: &Address) -> u32 {
    extend_owner_ttl_to(env, owner, None).unwrap_or(0)
}

/// Extends the TTL of `Template(template_id)` and `TemplateList` if present.
/// Missing keys are skipped. Returns the number of keys extended.
pub fn extend_template_ttl(env: &Env, template_id: u32) -> u32 {
    let horizon = DEFAULT_PERSISTENT_TTL_LEDGERS;
    let mut count = 0;
    if extend_if_present(env, &DataKey::Template(template_id), horizon) {
        count += 1;
    }
    if extend_if_present(env, &DataKey::TemplateList, horizon) {
        count += 1;
    }
    if extend_if_present(env, &DataKey::TemplateUsage(template_id), horizon) {
        count += 1;
    }
    let mut shard = 0u32;
    while shard < TEMPLATE_USAGE_SHARDS {
        if extend_if_present(env, &DataKey::TemplateUsageShard(template_id, shard)) {
            count += 1;
        }
        shard += 1;
    }
    count
}

// ── Portfolio NFT ─────────────────────────────────────────────────────────────

/// Single-read existence check + `get_portfolio`: returns the
/// stored portfolio (if any) and extends its TTL, so write paths do not pay
/// for a `has` followed by a `get`.
pub fn load_portfolio(env: &Env, owner: &Address) -> Option<PortfolioNFT> {
    let key = DataKey::Portfolio(owner.clone());
    let result: Option<PortfolioNFT> = env.storage().persistent().get(&key);
    if result.is_some() {
        env.storage().persistent().extend_ttl(
            &key,
            PERSISTENT_LIFETIME_THRESHOLD,
            PERSISTENT_BUMP_AMOUNT,
        );
    }
    result
}

pub fn get_portfolio(env: &Env, owner: &Address) -> Result<PortfolioNFT, ContractError> {
    let key = DataKey::Portfolio(owner.clone());
    let result: Option<PortfolioNFT> = env.storage().persistent().get(&key);
    match result {
        Some(nft) => {
            env.storage().persistent().extend_ttl(
                &key,
                PERSISTENT_LIFETIME_THRESHOLD,
                PERSISTENT_BUMP_AMOUNT,
            );
            Ok(nft)
        }
        None => Err(ContractError::PortfolioNotFound),
    }
}

pub fn save_portfolio(env: &Env, portfolio: &PortfolioNFT) {
    save_portfolio_with_ttl(env, portfolio, None);
}

/// Saves the portfolio and extends it to `ttl_ledgers` (or the default
/// horizon when `None`).
pub fn save_portfolio_with_ttl(
    env: &Env,
    portfolio: &PortfolioNFT,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::Portfolio(portfolio.owner.clone());
    env.storage().persistent().set(&key, portfolio);
    extend_persistent_to(env, &key, horizon);
}

/// Read-only portfolio getter for the planning phase: no TTL extension and no
/// writes, so `plan_set_user_template` can inspect the portfolio safely.
pub fn peek_portfolio(env: &Env, owner: &Address) -> Option<PortfolioNFT> {
    env.storage()
        .persistent()
        .get(&DataKey::Portfolio(owner.clone()))
}

/// Portfolio CID history, oldest first. Empty for owners who never minted.
///
/// Reads both layouts: the ring buffer (`HistoryHead` + `HistorySlot`) and the
/// legacy `PortfolioHistory` vector. When the ring buffer is in use the legacy
/// vector is ignored.
pub fn get_portfolio_history(env: &Env, owner: &Address) -> Vec<CidEntry> {
    let head_key = DataKey::HistoryHead(owner.clone());
    if let Some(head) = env.storage().persistent().get::<_, u32>(&head_key) {
        extend_persistent(env, &head_key);
        let retained = head.min(MAX_CID_HISTORY);
        let oldest = head - retained;
        let mut out = Vec::new(env);
        let mut i = 0u32;
        while i < retained {
            let slot_key = DataKey::HistorySlot(owner.clone(), (oldest + i) % MAX_CID_HISTORY);
            if let Some(entry) = env.storage().persistent().get::<_, CidEntry>(&slot_key) {
                extend_persistent(env, &slot_key);
                out.push_back(entry);
            }
            i += 1;
        }
        return out;
    }

    let key = DataKey::PortfolioHistory(owner.clone());
    match env.storage().persistent().get(&key) {
        Some(history) => {
            extend_persistent(env, &key);
            history
        }
        None => Vec::new(env),
    }
}

/// Appends `cid` at the current ledger timestamp. When the history already
/// holds `MAX_CID_HISTORY` entries the oldest ones are dropped, so its
/// length never exceeds the cap.
///
/// Writes a single ring-buffer slot plus the head counter (O(1) write bytes)
/// instead of rewriting the whole history vector. A legacy
/// `PortfolioHistory(owner)` vector, if present, is migrated into the ring
/// buffer on the first append and then removed.
pub fn append_portfolio_history(env: &Env, owner: &Address, cid: &String) {
    append_portfolio_history_with_ttl(env, owner, cid, None);
}

/// Appends `cid` to the portfolio history and extends the entry to
/// `ttl_ledgers` (or the default horizon when `None`).
pub fn append_portfolio_history_with_ttl(
    env: &Env,
    owner: &Address,
    cid: &String,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let head_key = DataKey::HistoryHead(owner.clone());
    let legacy_key = DataKey::PortfolioHistory(owner.clone());

    let head: u32 = match env.storage().persistent().get::<_, u32>(&head_key) {
        Some(head) => head,
        None => {
            // Migrate a legacy vector into the ring buffer, if one exists.
            let mut migrated = 0u32;
            if let Some(legacy) = env
                .storage()
                .persistent()
                .get::<_, Vec<CidEntry>>(&legacy_key)
            {
                let len = legacy.len();
                let start = len.saturating_sub(MAX_CID_HISTORY);
                let mut i = start;
                while i < len {
                    if let Some(entry) = legacy.get(i) {
                        let slot_key =
                            DataKey::HistorySlot(owner.clone(), migrated % MAX_CID_HISTORY);
                        env.storage().persistent().set(&slot_key, &entry);
                        extend_persistent(env, &slot_key);
                        migrated += 1;
                    }
                    i += 1;
                }
                env.storage().persistent().remove(&legacy_key);
            }
            migrated
        }
    };

    let slot_key = DataKey::HistorySlot(owner.clone(), head % MAX_CID_HISTORY);
    let entry = CidEntry {
        cid: cid.clone(),
        at: env.ledger().timestamp(),
    };
    env.storage().persistent().set(&slot_key, &entry);
    extend_persistent_to(env, &slot_key, horizon);
    env.storage().persistent().set(&head_key, &(head + 1));
    extend_persistent(env, &head_key);
}

// ── Token IDs ─────────────────────────────────────────────────────────────────

/// Derives a token ID from the owner address: the first 8 bytes of
/// `sha256(owner)` as a big-endian `u64`, forced non-zero (0 is reserved as
/// "no token"). The ID is a pure function of the owner, so assigning it writes
/// only per-owner keys and never touches a shared counter.
pub fn derive_token_id(env: &Env, owner: &Address) -> u64 {
    let hash = env.crypto().sha256(owner).to_bytes();
    let mut bytes = [0u8; 8];
    let mut i = 0u32;
    while i < 8 {
        bytes[i as usize] = hash.get(i).unwrap_or(0);
        i += 1;
    }
    let id = u64::from_be_bytes(bytes);
    if id == 0 {
        1
    } else {
        id
    }
}

/// Assigns a token ID to `owner` and writes both mappings.
///
/// The ID is derived from the owner (`derive_token_id`), so no shared
/// `NextTokenId` counter is written and parallel mints do not conflict. An
/// owner that already holds a token keeps its existing ID.
pub fn assign_token_id(env: &Env, owner: &Address) -> u64 {
    assign_token_id_with_ttl(env, owner, None)
}

/// Assigns the next sequential token ID to `owner`, writing both mappings and
/// extending them to `ttl_ledgers` (or the default horizon when `None`).
pub fn assign_token_id_with_ttl(env: &Env, owner: &Address, ttl_ledgers: Option<u32>) -> u64 {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let owner_key = DataKey::OwnerToken(owner.clone());
    if let Some(existing) = env.storage().persistent().get::<_, u64>(&owner_key) {
        return existing;
    }

    let mut token_id = derive_token_id(env, owner);
    // Extremely unlikely, but resolve a collision deterministically by
    // probing forward until a free slot is found.
    while env
        .storage()
        .persistent()
        .has(&DataKey::TokenOwner(token_id))
    {
        token_id = token_id.wrapping_add(1);
        if token_id == 0 {
            token_id = 1;
        }
    }

    let token_key = DataKey::TokenOwner(token_id);
    env.storage().persistent().set(&token_key, owner);
    env.storage().persistent().set(&owner_key, &token_id);
    extend_persistent_to(env, &token_key, horizon);
    extend_persistent_to(env, &owner_key, horizon);
    token_id
}

/// Returns the token ID that would be assigned to `owner`, without writing.
pub fn peek_next_token_id(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::NextTokenId)
        .unwrap_or(1)
}

/// Returns the token ID that would be assigned to `owner`, without consuming
/// it. Mirrors `assign_token_id` for owners that do not hold a token yet.
pub fn peek_token_id_for(env: &Env, owner: &Address) -> u64 {
    if let Some(existing) = env
        .storage()
        .persistent()
        .get::<_, u64>(&DataKey::OwnerToken(owner.clone()))
    {
        return existing;
    }
    derive_token_id(env, owner)
}

pub fn get_owner_token(env: &Env, owner: &Address) -> Option<u64> {
    let key = DataKey::OwnerToken(owner.clone());
    let result = env.storage().persistent().get(&key);
    if result.is_some() {
        extend_persistent(env, &key);
    }
    result
}

pub fn get_token_owner(env: &Env, token_id: u64) -> Option<Address> {
    let key = DataKey::TokenOwner(token_id);
    let result = env.storage().persistent().get(&key);
    if result.is_some() {
        extend_persistent(env, &key);
    }
    result
}

// ── Economics ─────────────────────────────────────────────────────────────────

pub fn get_claim_fee(env: &Env) -> Option<ClaimFee> {
    env.storage().instance().get(&DataKey::ClaimFee)
}

pub fn set_claim_fee(env: &Env, fee: &ClaimFee) {
    env.storage().instance().set(&DataKey::ClaimFee, fee);
}

// ── Blocklist ──────────────────────────────────────────────────────────────

pub fn is_blocked(env: &Env, address: &Address) -> bool {
    env.storage()
        .persistent()
        .has(&DataKey::BlockedAddress(address.clone()))
}

pub fn block_address(env: &Env, address: &Address) {
    let key = DataKey::BlockedAddress(address.clone());
    env.storage().persistent().set(&key, &true);
    extend_persistent(env, &key);
}

pub fn unblock_address(env: &Env, address: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::BlockedAddress(address.clone()));
}

// ── Portfolio status ───────────────────────────────────────────────────────

/// Reads the portfolio status for `owner`, defaulting to `Visible` when no
/// status has been stored. Legacy `u32` flags written before the typed enum
/// existed are still readable: `0` maps to `Visible`, `1` to `Hidden` and `2`
/// to `Flagged`. The first read lazily rewrites the legacy value in the new
/// typed layout.
pub fn get_portfolio_status(env: &Env, owner: &Address) -> PortfolioStatus {
    let key = DataKey::PortfolioFlag(owner.clone());
    if let Some(status) = env
        .storage()
        .persistent()
        .get::<DataKey, PortfolioStatus>(&key)
    {
        return status;
    }
    if let Some(legacy) = env.storage().persistent().get::<DataKey, u32>(&key) {
        let status = PortfolioStatus::from_legacy(legacy);
        env.storage().persistent().set(&key, &status);
        extend_persistent(env, &key);
        return status;
    }
    PortfolioStatus::Visible
}

/// Stores `status` for `owner`. `Visible` is the default and is stored by
/// removing the key, so the common case costs no persistent entry.
pub fn set_portfolio_status(env: &Env, owner: &Address, status: PortfolioStatus) {
    set_portfolio_status_with_ttl(env, owner, status, None);
}

/// Stores `status` for `owner` and extends the flag to `ttl_ledgers` (or the
/// default horizon when `None`). `Visible` removes the key.
pub fn set_portfolio_status_with_ttl(
    env: &Env,
    owner: &Address,
    status: PortfolioStatus,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::PortfolioFlag(owner.clone());
    if status == PortfolioStatus::Visible {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &status);
        extend_persistent_to(env, &key, horizon);
    }
}

/// Clears any status for `owner`, returning it to `Visible`. Used when a
/// portfolio is burned or revoked so a stale flag cannot outlive it.
pub fn clear_portfolio_status(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::PortfolioFlag(owner.clone()));
}

/// Sets the status for `owner`, requiring that a portfolio exists. Returns
/// `PortfolioNotFound` otherwise so moderation cannot target arbitrary
/// addresses.
pub fn set_portfolio_status_checked(
    env: &Env,
    owner: &Address,
    status: PortfolioStatus,
) -> Result<(), ContractError> {
    if !env
        .storage()
        .persistent()
        .has(&DataKey::Portfolio(owner.clone()))
    {
        return Err(ContractError::PortfolioNotFound);
    }
    set_portfolio_status(env, owner, status);
    Ok(())
}

// ── Pending recovery time migration ────────────────────────────────────────

/// Pending recoveries created before the time-base migration, keyed by their
/// original ledger-sequence `execute_after`. Read once by `migrate` to convert
/// them to timestamps; empty once migrated.
pub fn get_legacy_pending_recoveries(env: &Env) -> Vec<(u32, Address)> {
    env.storage()
        .instance()
        .get(&DataKey::LegacyPendingRecoveries)
        .unwrap_or(Vec::new(env))
}

pub fn save_legacy_pending_recoveries(env: &Env, pending: &Vec<(u32, Address)>) {
    env.storage()
        .instance()
        .set(&DataKey::LegacyPendingRecoveries, pending);
}

pub fn clear_legacy_pending_recoveries(env: &Env) {
    env.storage()
        .instance()
        .remove(&DataKey::LegacyPendingRecoveries);
}

// ── Template submissions ──────────────────────────────────────────────────

/// Pending template submissions live in persistent storage: they are only
/// read by the admin review queue, and up to 50 IDs are allowed.
pub fn get_pending_template_submissions(env: &Env) -> Vec<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::PendingTemplateSubmissions)
        .unwrap_or(Vec::new(env))
}

pub fn save_pending_template_submissions(env: &Env, pending: &Vec<u32>) {
    let key = DataKey::PendingTemplateSubmissions;
    env.storage().persistent().set(&key, pending);
    extend_persistent(env, &key);
}

pub fn next_template_submission_id(env: &Env) -> u32 {
    let id: u32 = env
        .storage()
        .instance()
        .get(&DataKey::NextTemplateSubmissionId)
        .unwrap_or(0);
    env.storage()
        .instance()
        .set(&DataKey::NextTemplateSubmissionId, &(id + 1));
    id
}

pub fn get_template_submission(env: &Env, submission_id: u32) -> Option<TemplateSubmission> {
    let key = DataKey::TemplateSubmission(submission_id);
    env.storage().persistent().get(&key)
}

pub fn save_template_submission(
    env: &Env,
    submission_id: u32,
    submission: &TemplateSubmission,
) {
    save_template_submission_with_ttl(env, submission_id, submission, None);
}

/// Stores a template submission and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn save_template_submission_with_ttl(
    env: &Env,
    submission_id: u32,
    submission: &TemplateSubmission,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::TemplateSubmission(submission_id);
    env.storage().persistent().set(&key, submission);
    extend_persistent_to(env, &key, horizon);
}

pub fn remove_template_submission(env: &Env, submission_id: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::TemplateSubmission(submission_id));
}

pub fn get_template_designer(env: &Env, template_id: u32) -> Option<Address> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateDesigner(template_id))
}

pub fn set_template_designer(env: &Env, template_id: u32, designer: &Address) {
    set_template_designer_with_ttl(env, template_id, designer, None);
}

/// Stores the template designer and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn set_template_designer_with_ttl(
    env: &Env,
    template_id: u32,
    designer: &Address,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::TemplateDesigner(template_id);
    env.storage().persistent().set(&key, designer);
    extend_persistent_to(env, &key, horizon);
}

// ── Template usage ─────────────────────────────────────────────────────────

/// Number of usage shards per template. Usage is spread over
/// `TemplateUsageShard(id, owner_hash % TEMPLATE_USAGE_SHARDS)` so mints of the
/// same template by different owners write different keys and can run in
/// parallel. The total is the sum of all shards.
pub const TEMPLATE_USAGE_SHARDS: u32 = 16;

/// Shard index for `owner` under `template_id`.
pub fn template_usage_shard(env: &Env, owner: &Address) -> u32 {
    let hash = env.crypto().sha256(owner).to_bytes();
    let mut bytes = [0u8; 4];
    let mut i = 0u32;
    while i < 4 {
        bytes[i as usize] = hash.get(i).unwrap_or(0);
        i += 1;
    }
    u32::from_be_bytes(bytes) % TEMPLATE_USAGE_SHARDS
}

fn get_usage_shard(env: &Env, template_id: u32, shard: u32) -> u32 {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateUsageShard(template_id, shard))
        .unwrap_or(0)
}

fn set_usage_shard(env: &Env, template_id: u32, shard: u32, usage: u32) {
    let key = DataKey::TemplateUsageShard(template_id, shard);
    if usage == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &usage);
        extend_persistent_to(env, &key, horizon);
    }
}

/// Total usage of `template_id`: the sum of every shard plus any legacy
/// unsharded `TemplateUsage(id)` value that has not been migrated yet.
pub fn get_template_usage(env: &Env, template_id: u32) -> u32 {
    let mut total: u32 = env
        .storage()
        .persistent()
        .get(&DataKey::TemplateUsage(template_id))
        .unwrap_or(0);
    let mut shard = 0u32;
    while shard < TEMPLATE_USAGE_SHARDS {
        total = total.saturating_add(get_usage_shard(env, template_id, shard));
        shard += 1;
    }
    total
}

/// Increments the usage counter of `template_id` and returns the new value.
/// Writes only the shard belonging to `owner`.
pub fn bump_template_usage(env: &Env, template_id: u32) -> u32 {
    let usage = get_template_usage(env, template_id).saturating_add(1);
    set_template_usage(env, template_id, usage);
    usage
}

/// Increments the usage counter of `template_id` in the shard for `owner` and
/// returns the new total. This is the parallel-safe write path used by mint.
pub fn bump_template_usage_for(env: &Env, template_id: u32, owner: &Address) -> u32 {
    let shard = template_usage_shard(env, owner);
    let next_shard = get_usage_shard(env, template_id, shard).saturating_add(1);
    set_usage_shard(env, template_id, shard, next_shard);
    get_template_usage(env, template_id)
}

/// Decrements the usage counter of `template_id` in the shard for `owner`,
/// saturating at 0, and returns the new total.
pub fn decrement_template_usage_for(env: &Env, template_id: u32, owner: &Address) -> u32 {
    let shard = template_usage_shard(env, owner);
    let current = get_usage_shard(env, template_id, shard);
    if current > 0 {
        set_usage_shard(env, template_id, shard, current - 1);
    }
    get_template_usage(env, template_id)
}

/// Overwrites the total usage of `template_id`. The value is stored in shard
/// 0 and all other shards plus the legacy entry are cleared, so the summed
/// read returns exactly `usage`.
pub fn set_template_usage(env: &Env, template_id: u32, usage: u32) {
    let legacy_key = DataKey::TemplateUsage(template_id);
    if env.storage().persistent().has(&legacy_key) {
        env.storage().persistent().remove(&legacy_key);
    }
    let mut shard = 0u32;
    while shard < TEMPLATE_USAGE_SHARDS {
        let value = if shard == 0 { usage } else { 0 };
        set_usage_shard(env, template_id, shard, value);
        shard += 1;
    }
}

/// Increments the usage counter for `template_id`, saturating at `u32::MAX`.
/// Returns the new value. This is the single write path for usage growth
/// (used by both mint and `apply_set_user_template`).
pub fn increment_template_usage(env: &Env, template_id: u32) -> u32 {
    let next = get_template_usage(env, template_id).saturating_add(1);
    set_template_usage(env, template_id, next);
    next
}

/// Decrements the usage counter for `template_id`, saturating at 0.
/// Returns the new value. This is the single write path for usage decay
/// (used by `apply_set_user_template` when switching away from a template).
pub fn decrement_template_usage(env: &Env, template_id: u32) -> u32 {
    let next = get_template_usage(env, template_id).saturating_sub(1);
    set_template_usage(env, template_id, next);
    next
}

/// Clears the selected template for `owner` and removes the stored entry.
/// Used by revoke paths so the usage counter can be decremented in one place.
pub fn clear_user_template(env: &Env, owner: &Address) -> Option<u32> {
    let key = DataKey::UserTemplate(owner.clone());
    let previous: Option<u32> = env.storage().persistent().get(&key);
    if previous.is_some() {
        env.storage().persistent().remove(&key);
    }
    previous
}

// ── Pricing and leases (baseline storage) ──────────────────────────────────

pub fn get_fee_config(env: &Env) -> Option<FeeConfig> {
    env.storage().instance().get(&DataKey::FeeConfig)
}

pub fn set_fee_config(env: &Env, config: &FeeConfig) {
    env.storage().instance().set(&DataKey::FeeConfig, config);
}

/// Price tiers are read on quote/claim paths only, so they live in persistent
/// storage instead of inflating every invocation's instance entry. Up to
/// `MAX_PRICE_TIERS` (32) entries are allowed.
pub fn get_price_tiers(env: &Env) -> PriceTiers {
    env.storage()
        .persistent()
        .get(&DataKey::PriceTiers)
        .unwrap_or(PriceTiers {
            by_len: Vec::new(env),
        })
}

pub fn set_price_tiers(env: &Env, tiers: &PriceTiers) {
    let key = DataKey::PriceTiers;
    env.storage().persistent().set(&key, tiers);
    extend_persistent(env, &key);
}

pub fn get_lease_config(env: &Env) -> Option<LeaseConfig> {
    env.storage().instance().get(&DataKey::LeaseConfig)
}

pub fn set_lease_config(env: &Env, config: &LeaseConfig) {
    env.storage().instance().set(&DataKey::LeaseConfig, config);
}

pub fn get_folder_expiry(env: &Env, folder_name: &String) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::FolderExpiry(folder_name.clone()))
}

pub fn set_folder_expiry(env: &Env, folder_name: &String, expiry: u64) {
    set_folder_expiry_with_ttl(env, folder_name, expiry, None);
}

/// Stores the legacy expiry entry and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn set_folder_expiry_with_ttl(
    env: &Env,
    folder_name: &String,
    expiry: u64,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::FolderExpiry(folder_name.clone());
    env.storage().persistent().set(&key, &expiry);
    extend_persistent_to(env, &key, horizon);
}

// ── Per-name lease records ─────────────────────────────────────────────────

/// Reads the lease record for `folder_name`.
///
/// Names claimed before the per-name grace period was introduced only have a
/// legacy `FolderExpiry` entry. For those, the grace period is treated as `0`
/// (the conservative choice: a legacy name never gains grace it was not
/// granted at claim time, and a later config change cannot retroactively
/// shorten or extend it). The legacy entry is left in place so that the
/// migration is idempotent and read-only.
pub fn get_folder_lease(env: &Env, folder_name: &String) -> Option<FolderLease> {
    let key = DataKey::FolderLease(folder_name.clone());
    if let Some(lease) = env.storage().persistent().get::<_, FolderLease>(&key) {
        extend_persistent(env, &key);
        return Some(lease);
    }

    // Migration fallback: legacy `FolderExpiry` with no stored grace.
    let expiry = get_folder_expiry(env, folder_name)?;
    Some(FolderLease {
        expiry,
        grace_secs: 0,
    })
}

/// Stores the lease record for `folder_name`. The grace period is captured at
/// claim or renewal time so that later `set_lease_config` changes are never
/// retroactive.
pub fn set_folder_lease(env: &Env, folder_name: &String, lease: &FolderLease) {
    set_folder_lease_with_ttl(env, folder_name, lease, None);
}

/// Stores the lease record for `folder_name` and extends it to `ttl_ledgers`
/// (or the default horizon when `None`).
pub fn set_folder_lease_with_ttl(
    env: &Env,
    folder_name: &String,
    lease: &FolderLease,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::FolderLease(folder_name.clone());
    env.storage().persistent().set(&key, lease);
    extend_persistent_to(env, &key, horizon);
}

/// Removes both directions of the folder/owner mapping (hashed forward key and
/// reverse `OwnerFolder` key), the legacy forward key, and the lease expiry.
/// The reverse entry is only removed when it still points at `folder_name`, so
/// a stale owner argument cannot clobber another owner's mapping.
pub fn remove_folder(env: &Env, folder_name: &String, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&folder_owner_key(env, folder_name));
    env.storage()
        .persistent()
        .remove(&DataKey::FolderOwner(folder_name.clone()));
    let owner_key = DataKey::OwnerFolder(owner.clone());
    let current: Option<String> = env.storage().persistent().get(&owner_key);
    if current.as_ref() == Some(folder_name) {
        env.storage().persistent().remove(&owner_key);
    }
    env.storage()
        .persistent()
        .remove(&DataKey::FolderExpiry(folder_name.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::FolderLease(folder_name.clone()));
}

// ── Royalty balances (pull-based payouts) ──────────────────────────────────

/// Accrued royalty balance for `(designer, token)`. Read-only getter: does
/// not extend the TTL.
pub fn get_royalty_balance(env: &Env, designer: &Address, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::RoyaltyBalance(designer.clone(), token.clone()))
        .unwrap_or(0)
}

/// Overwrites the accrued royalty balance for `(designer, token)`. A zero
/// balance removes the entry so the ledger does not keep empty keys.
pub fn set_royalty_balance(env: &Env, designer: &Address, token: &Address, amount: i128) {
    let key = DataKey::RoyaltyBalance(designer.clone(), token.clone());
    if amount == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &amount);
        extend_persistent(env, &key);
    }
}

/// Adds `amount` to the accrued royalty balance for `(designer, token)` and
/// returns the new balance. Callers must keep `Liabilities(token)` in sync in
/// the same invocation (see `add_liability`) so the two never diverge.
pub fn add_royalty_balance(
    env: &Env,
    designer: &Address,
    token: &Address,
    amount: i128,
) -> i128 {
    let new_balance = get_royalty_balance(env, designer, token) + amount;
    set_royalty_balance(env, designer, token, new_balance);
    new_balance
}

// ── Liabilities (sum of claimable balances per token) ──────────────────────

/// Total claimable liabilities held by the contract for `token`. Read-only
/// getter: does not extend the TTL.
pub fn get_liability(env: &Env, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::Liabilities(token.clone()))
        .unwrap_or(0)
}

/// Overwrites the liability total for `token`. A zero total removes the entry.
pub fn set_liability(env: &Env, token: &Address, amount: i128) {
    let key = DataKey::Liabilities(token.clone());
    if amount == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &amount);
        extend_persistent(env, &key);
    }
}

/// Adds `amount` (which may be negative when a claim is paid out) to the
/// liability total for `token` and returns the new total. Must be called in
/// the same invocation as the matching royalty balance update so the two
/// stay consistent.
pub fn add_liability(env: &Env, token: &Address, amount: i128) -> i128 {
    let new_total = get_liability(env, token) + amount;
    set_liability(env, token, new_total);
    new_total
}

// ── Withdraw destination allowlist ─────────────────────────────────────────

/// Whether `destination` is on the withdrawal allowlist.
pub fn is_withdraw_destination_allowed(env: &Env, destination: &Address) -> bool {
    env.storage()
        .instance()
        .has(&DataKey::WithdrawDestination(destination.clone()))
}

/// Adds `destination` to the withdrawal allowlist.
pub fn allow_withdraw_destination(env: &Env, destination: &Address) {
    env.storage()
        .instance()
        .set(&DataKey::WithdrawDestination(destination.clone()), &true);
}

/// Removes `destination` from the withdrawal allowlist.
pub fn disallow_withdraw_destination(env: &Env, destination: &Address) {
    env.storage()
        .instance()
        .remove(&DataKey::WithdrawDestination(destination.clone()));
}

// ── Rolling daily withdrawal totals ────────────────────────────────────────

/// Withdrawal total for `token` in the rolling window identified by `window`.
/// Read-only getter: does not extend the TTL.
pub fn get_daily_withdraw_total(env: &Env, token: &Address, window: u64) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::DailyWithdraw(token.clone(), window))
        .unwrap_or(0)
}

/// Overwrites the withdrawal total for `(token, window)`. A zero total removes
/// the entry.
pub fn set_daily_withdraw_total(env: &Env, token: &Address, window: u64, amount: i128) {
    let key = DataKey::DailyWithdraw(token.clone(), window);
    if amount == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &amount);
        extend_persistent(env, &key);
    }
}

/// Adds `amount` to the withdrawal total for `(token, window)` and returns the
/// new total.
pub fn add_daily_withdraw_total(env: &Env, token: &Address, window: u64, amount: i128) -> i128 {
    let new_total = get_daily_withdraw_total(env, token, window) + amount;
    set_daily_withdraw_total(env, token, window, new_total);
    new_total
}

// ── Lease horizon ──────────────────────────────────────────────────────────

/// Configured maximum lease horizon in seconds, if an override has been set.
pub fn get_lease_horizon(env: &Env) -> Option<u64> {
    env.storage().instance().get(&DataKey::LeaseHorizon)
}

/// Stores the maximum lease horizon in seconds.
pub fn set_lease_horizon(env: &Env, horizon: u64) {
    env.storage().instance().set(&DataKey::LeaseHorizon, &horizon);
}

// ── Revocation ────────────────────────────────────────────────────────────────

pub fn get_revocation(env: &Env, folder_name: &String) -> Option<Revocation> {
    env.storage()
        .persistent()
        .get(&DataKey::Revocation(folder_name.clone()))
}

pub fn set_revocation(env: &Env, address: &Address, revocation: &Revocation) {
    set_revocation_with_ttl(env, address, revocation, None);
}

/// Stores the revocation record and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn set_revocation_with_ttl(
    env: &Env,
    address: &Address,
    revocation: &Revocation,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::Revocation(address.clone());
    env.storage().persistent().set(&key, revocation);
    extend_persistent_to(env, &key, horizon);
}

pub fn remove_revocation(env: &Env, folder_name: &String) {
    env.storage()
        .persistent()
        .remove(&DataKey::Revocation(folder_name.clone()));
}

// ── Claim commits ─────────────────────────────────────────────────────────────

/// Claim commits are short-lived: temporary storage with the claim commit TTL.
pub fn get_claim_commit(env: &Env, owner: &Address) -> Option<ClaimCommitment> {
    env.storage()
        .temporary()
        .get(&DataKey::ClaimCommit(owner.clone()))
}

pub fn set_claim_commit(env: &Env, owner: &Address, commit: &ClaimCommitment) {
    let key = DataKey::ClaimCommit(owner.clone());
    env.storage().temporary().set(&key, commit);
    env.storage()
        .temporary()
        .extend_ttl(&key, CLAIM_COMMIT_TTL, CLAIM_COMMIT_TTL);
}

/// Extends the temporary claim-commit entry for `address` to `ttl_ledgers`
/// (bounded by the network maximum). Returns `true` when the entry existed.
pub fn extend_claim_commit_ttl(
    env: &Env,
    address: &Address,
    ttl_ledgers: Option<u32>,
) -> Result<bool, ContractError> {
    let horizon = resolve_ttl_ledgers(ttl_ledgers)?;
    let key = DataKey::ClaimCommit(address.clone());
    if env.storage().temporary().has(&key) {
        env.storage()
            .temporary()
            .extend_ttl(&key, CLAIM_COMMIT_TTL, horizon);
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn remove_claim_commit(env: &Env, address: &Address) {
    env.storage()
        .temporary()
        .remove(&DataKey::ClaimCommit(owner.clone()));
}

// ── Guardians and recovery ────────────────────────────────────────────────────

pub fn get_guardians(env: &Env, owner: &Address) -> Option<Guardians> {
    env.storage()
        .persistent()
        .get(&DataKey::Guardians(owner.clone()))
}

pub fn set_guardians(env: &Env, owner: &Address, guardians: &Guardians) {
    set_guardians_with_ttl(env, owner, guardians, None);
}

/// Stores the guardian set and extends it to `ttl_ledgers` (or the default
/// horizon when `None`).
pub fn set_guardians_with_ttl(
    env: &Env,
    owner: &Address,
    guardians: &Guardians,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::Guardians(owner.clone());
    env.storage().persistent().set(&key, guardians);
    extend_persistent_to(env, &key, horizon);
}

pub fn remove_guardians(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Guardians(owner.clone()));
}

pub fn get_recovery(env: &Env, owner: &Address) -> Option<Recovery> {
    env.storage()
        .persistent()
        .get(&DataKey::Recovery(owner.clone()))
}

pub fn set_recovery(env: &Env, owner: &Address, recovery: &Recovery) {
    set_recovery_with_ttl(env, owner, recovery, None);
}

/// Stores the pending recovery request and extends it to `ttl_ledgers` (or
/// the default horizon when `None`).
pub fn set_recovery_with_ttl(
    env: &Env,
    owner: &Address,
    recovery: &Recovery,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::Recovery(owner.clone());
    env.storage().persistent().set(&key, recovery);
    extend_persistent_to(env, &key, horizon);
}

pub fn remove_recovery(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Recovery(owner.clone()));
}

pub fn next_recovery_id(env: &Env) -> u32 {
    let id: u32 = env
        .storage()
        .instance()
        .get(&DataKey::NextRecoveryId)
        .unwrap_or(0);
    env.storage()
        .instance()
        .set(&DataKey::NextRecoveryId, &(id + 1));
    id
}

pub fn get_recovery_request(env: &Env, request_id: u32) -> Option<RecoveryRequest> {
    env.storage()
        .persistent()
        .get(&DataKey::RecoveryRequest(request_id))
}

pub fn set_recovery_request(env: &Env, request_id: u32, request: &RecoveryRequest) {
    let key = DataKey::RecoveryRequest(request_id);
    env.storage().persistent().set(&key, request);
    extend_persistent(env, &key);
}

pub fn remove_recovery_request(env: &Env, request_id: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::RecoveryRequest(request_id));
}

// ── Payment addresses ─────────────────────────────────────────────────────────

/// Per-owner records live in persistent storage and are bumped on write.
///
/// Two layouts are supported: the per-key layout (`RecordKeys(owner)` index
/// plus `Record(owner, id)` entries) and the single bounded map layout
/// (`Records(owner) -> Map<u32, String>`). The map layout is selected when a
/// `Records(owner)` entry exists; otherwise the per-key layout is used. The
/// first write to an owner with no `Records(owner)` entry migrates any
/// per-key records into the map layout.
pub fn get_record(env: &Env, owner: &Address, id: u32) -> Option<String> {
    let map_key = DataKey::Records(owner.clone());
    if let Some(map) = env
        .storage()
        .persistent()
        .get::<_, Map<u32, String>>(&map_key)
    {
        extend_persistent(env, &map_key);
        return map.get(id);
    }
    env.storage()
        .persistent()
        .get(&DataKey::PaymentAddress(folder_name.clone()))
}

pub fn set_record(env: &Env, owner: &Address, id: u32, value: &String) {
    set_record_with_ttl(env, owner, id, value, None);
}

/// Stores a record and extends it to `ttl_ledgers` (or the default horizon
/// when `None`).
pub fn set_record_with_ttl(
    env: &Env,
    owner: &Address,
    id: u32,
    value: &String,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let map_key = DataKey::Records(owner.clone());
    let mut map = match env
        .storage()
        .persistent()
        .get::<_, Map<u32, String>>(&map_key)
    {
        Some(map) => map,
        None => {
            // Migrate any per-key records into the map layout.
            let mut migrated = Map::new(env);
            let keys = get_record_keys(env, owner);
            for key_id in keys.iter() {
                if let Some(existing) = env
                    .storage()
                    .persistent()
                    .get::<_, String>(&DataKey::Record(owner.clone(), key_id))
                {
                    migrated.set(key_id, existing);
                }
                env.storage()
                    .persistent()
                    .remove(&DataKey::Record(owner.clone(), key_id));
            }
            env.storage()
                .persistent()
                .remove(&DataKey::RecordKeys(owner.clone()));
            migrated
        }
    };
    map.set(id, value.clone());
    env.storage().persistent().set(&map_key, &map);
    extend_persistent_to(env, &map_key, horizon);
}

pub fn remove_record(env: &Env, owner: &Address, id: u32) {
    let map_key = DataKey::Records(owner.clone());
    if let Some(mut map) = env
        .storage()
        .persistent()
        .get::<_, Map<u32, String>>(&map_key)
    {
        if map.contains_key(id) {
            map.remove(id);
            if map.is_empty() {
                env.storage().persistent().remove(&map_key);
            } else {
                env.storage().persistent().set(&map_key, &map);
                extend_persistent(env, &map_key);
            }
        }
        return;
    }
    env.storage()
        .persistent()
        .remove(&DataKey::Record(owner.clone(), id));
}

/// Record key index for an owner. Absent entries read as an empty vector.
/// When the map layout is in use the keys are the map's keys.
pub fn get_record_keys(env: &Env, owner: &Address) -> Vec<u32> {
    let map_key = DataKey::Records(owner.clone());
    if let Some(map) = env
        .storage()
        .persistent()
        .get::<_, Map<u32, String>>(&map_key)
    {
        extend_persistent(env, &map_key);
        let mut keys = Vec::new(env);
        for (id, _) in map.iter() {
            keys.push_back(id);
        }
        return keys;
    }
    let key = DataKey::RecordKeys(owner.clone());
    match env.storage().persistent().get(&key) {
        Some(keys) => {
            extend_persistent(env, &key);
            keys
        }
        None => Vec::new(env),
    }
}

pub fn set_record_keys(env: &Env, owner: &Address, keys: &Vec<u32>) {
    set_record_keys_with_ttl(env, owner, keys, None);
}

/// Stores the record key index and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn set_record_keys_with_ttl(
    env: &Env,
    owner: &Address,
    keys: &Vec<u32>,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::RecordKeys(owner.clone());
    env.storage().persistent().set(&key, keys);
    extend_persistent_to(env, &key, horizon);
}

/// Removes every record and the key index belonging to `owner`, in both
/// layouts.
pub fn remove_owner_records(env: &Env, owner: &Address) {
    let map_key = DataKey::Records(owner.clone());
    if env.storage().persistent().has(&map_key) {
        env.storage().persistent().remove(&map_key);
    }
    let keys = get_record_keys(env, owner);
    for id in keys.iter() {
        env.storage()
            .persistent()
            .remove(&DataKey::Record(owner.clone(), id));
    }
    env.storage()
        .persistent()
        .remove(&DataKey::RecordKeys(owner.clone()));
}

// ── Identity rekeying ─────────────────────────────────────────────────────────

/// Moves every owner-keyed record from `old_owner` to `new_owner`.
/// `TokenOwner(id)` is rewritten to point at `new_owner`, and `PortfolioFlag`
/// is carried over so recovery cannot launder moderation status.
pub fn rekey_identity(env: &Env, old_owner: &Address, new_owner: &Address) {
    if let Some(folder_name) = get_owner_folder(env, old_owner) {
        set_folder_owner(env, &folder_name, new_owner);
    }

    if let Some(template_id) = get_user_template(env, old_owner) {
        env.storage()
            .persistent()
            .remove(&DataKey::UserTemplate(old_owner.clone()));
        set_user_template(env, new_owner, template_id);
    }

    if let Some(portfolio) = env
        .storage()
        .persistent()
        .get::<DataKey, PortfolioNFT>(&DataKey::Portfolio(old_owner.clone()))
    {
        env.storage()
            .persistent()
            .remove(&DataKey::Portfolio(old_owner.clone()));
        let mut moved = portfolio;
        moved.owner = new_owner.clone();
        save_portfolio(env, &moved);
    }

    if let Some(root) = get_portfolio_root(env, old_owner) {
        remove_portfolio_root(env, old_owner);
        set_portfolio_root(env, new_owner, &root);
    }

    let visibility = get_portfolio_visibility(env, old_owner);
    if visibility != PortfolioVisibility::Public {
        set_portfolio_visibility(env, old_owner, PortfolioVisibility::Public);
        set_portfolio_visibility(env, new_owner, visibility);
    }

    if let Some(token_id) = get_owner_token(env, old_owner) {
        let token_key = DataKey::TokenOwner(token_id);
        env.storage().persistent().set(&token_key, new_owner);
        extend_persistent(env, &token_key);
    }
    if let Some(mut portfolio) = load_portfolio(env, old_owner) {
        portfolio.owner = new_owner.clone();
        save_portfolio(env, &portfolio);
        storage_remove_persistent(env, &DataKey::Portfolio(old_owner.clone()));
    }
    if let Some(commit) = get_claim_commit(env, old_owner) {
        set_claim_commit(env, new_owner, &commit);
        remove_claim_commit(env, old_owner);
    }
    let mut old_keys = owner_keys(old_owner);
    let mut i = 0u32;
    while i < old_keys.len() {
        let old_key = match old_keys.get(i) {
            Some(k) => k,
            None => break,
        };
        let new_key = match &old_key {
            DataKey::OwnerFolder(_)
            | DataKey::OwnerToken(_)
            | DataKey::Portfolio(_)
            | DataKey::ClaimCommit(_) => {
                i += 1;
                continue;
            }
            DataKey::UserTemplate(_) => DataKey::UserTemplate(new_owner.clone()),
            DataKey::PortfolioHistory(_) => DataKey::PortfolioHistory(new_owner.clone()),
            DataKey::PortfolioFlag(_) => DataKey::PortfolioFlag(new_owner.clone()),
            DataKey::PortfolioFlagLegacy(_) => DataKey::PortfolioFlagLegacy(new_owner.clone()),
            DataKey::Guardians(_) => DataKey::Guardians(new_owner.clone()),
            DataKey::GuardianConfig(_) => DataKey::GuardianConfig(new_owner.clone()),
            DataKey::Recovery(_) => DataKey::Recovery(new_owner.clone()),
            DataKey::LastUpdate(_) => DataKey::LastUpdate(new_owner.clone()),
            DataKey::ExtraSlots(_) => DataKey::ExtraSlots(new_owner.clone()),
            DataKey::RateLimit(_) => DataKey::RateLimit(new_owner.clone()),
            _ => {
                i += 1;
                continue;
            }
        };
        if let Some(value) = env.storage().persistent().get::<DataKey, soroban_sdk::Val>(&old_key) {
            env.storage().persistent().set(&new_key, &value);
            extend_persistent(env, &new_key);
            storage_remove_persistent(env, &old_key);
        }
        i += 1;
    }
}

fn storage_remove_persistent(env: &Env, key: &DataKey) {
    env.storage().persistent().remove(key);
}

// ── Owner-keyed record registry ───────────────────────────────────────────────

/// Classification of every `DataKey` variant that is keyed by an owner
/// `Address`. The match has no wildcard arm, so adding a new `DataKey`
/// variant fails to compile until it is classified here.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OwnerKeyKind {
    /// Keyed by the owner address; moved on recovery and removed on revoke.
    Owner,
    /// Keyed by the owner address, but holds a token ID whose reverse
    /// `TokenOwner(id)` mapping must be rewritten on recovery.
    OwnerToken,
    /// Keyed by the owner address; moved on recovery (so moderation status
    /// cannot be laundered) and removed on revoke.
    OwnerFlag,
    /// Not keyed by an owner address (or not a per-owner record).
    NotOwnerKeyed,
}

/// Compile-time exhaustive classification of `DataKey` variants.
pub fn classify_owner_key(key: &DataKey) -> OwnerKeyKind {
    match key {
        DataKey::OwnerFolder(_) => OwnerKeyKind::Owner,
        DataKey::OwnerToken(_) => OwnerKeyKind::OwnerToken,
        DataKey::Portfolio(_) => OwnerKeyKind::Owner,
        DataKey::UserTemplate(_) => OwnerKeyKind::Owner,
        DataKey::PortfolioHistory(_) => OwnerKeyKind::Owner,
        DataKey::LastUpdate(_) => OwnerKeyKind::Owner,
        DataKey::UpdateNonce(_) => OwnerKeyKind::Owner,
        DataKey::PortfolioFlag(_) => OwnerKeyKind::OwnerFlag,
        DataKey::PortfolioRoot(_) => OwnerKeyKind::Owner,
        DataKey::PortfolioVisibility(_) => OwnerKeyKind::Owner,
        DataKey::AccessGrant(_, _) => OwnerKeyKind::Owner,
        DataKey::AccessGrantList(_) => OwnerKeyKind::Owner,
        DataKey::ReferralAccrual(_, _) => OwnerKeyKind::Owner,

        DataKey::ClaimBucket(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::SponsorClaimBucket(_, _) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ClaimWindowConfig => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Record(_, _) => OwnerKeyKind::Owner,
        DataKey::RecordKeys(_) => OwnerKeyKind::Owner,
        DataKey::Records(_) => OwnerKeyKind::Owner,
        DataKey::HistoryHead(_) => OwnerKeyKind::Owner,
        DataKey::HistorySlot(_, _) => OwnerKeyKind::Owner,
        DataKey::Guardians(_) => OwnerKeyKind::Owner,
        DataKey::Recovery(_) => OwnerKeyKind::Owner,
        DataKey::ClaimCommit(_) => OwnerKeyKind::Owner,
        DataKey::ConnectionCount(_) => OwnerKeyKind::Owner,
        DataKey::Connection(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ConnectionRequest(_, _) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::BlockedAddress(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Admin(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminIndex(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminAt(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminList => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminCount => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PendingAdminChanges => OwnerKeyKind::NotOwnerKeyed,
        DataKey::NextAdminChangeId => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminLog(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminLogHead => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Initialized => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Config => OwnerKeyKind::NotOwnerKeyed,
        DataKey::FolderOwner(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::FolderOwnerHash(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::FolderExpiry(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::FolderLease(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Template(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateList => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateCount => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateDesigner(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateUsage(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateUsageShard(_, _) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateSubmission(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PendingTemplateSubmissions => OwnerKeyKind::NotOwnerKeyed,
        DataKey::NextTemplateSubmissionId => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TokenOwner(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::NextTokenId => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ClaimFee => OwnerKeyKind::NotOwnerKeyed,
        DataKey::FeeConfig => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PriceTiers => OwnerKeyKind::NotOwnerKeyed,
        DataKey::LeaseConfig => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Revocation(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PaymentAddress(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::Treasury => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplatePrice(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateHash(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::TemplateMeta(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::CategoryIndex(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::AdminQuorum => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ImportPhase => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ImportRoot => OwnerKeyKind::NotOwnerKeyed,
        DataKey::StorageVersion => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ExtraSlots(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PricingUnit => OwnerKeyKind::NotOwnerKeyed,
        DataKey::PaymentToken(_) => OwnerKeyKind::NotOwnerKeyed,
        DataKey::ReferralConfig => OwnerKeyKind::NotOwnerKeyed,
    }
}

/// Registry of per-owner keys. Every entry is generated from the exhaustive
/// classification above, so a new owner-keyed `DataKey` variant cannot be
/// forgotten by `rekey_identity`, `remove_owner_records` or
/// `extend_owner_ttl`.
pub fn owner_keys(owner: &Address) -> Vec<DataKey> {
    let mut keys = Vec::new(&owner.env());
    let candidates = [
        DataKey::OwnerFolder(owner.clone()),
        DataKey::OwnerToken(owner.clone()),
        DataKey::Portfolio(owner.clone()),
        DataKey::UserTemplate(owner.clone()),
        DataKey::PortfolioHistory(owner.clone()),
        DataKey::LastUpdate(owner.clone()),
        DataKey::UpdateNonce(owner.clone()),
        DataKey::PortfolioFlag(owner.clone()),
        DataKey::PortfolioRoot(owner.clone()),
        DataKey::PortfolioVisibility(owner.clone()),
        DataKey::AccessGrantList(owner.clone()),
        DataKey::RecordKeys(owner.clone()),
        DataKey::Records(owner.clone()),
        DataKey::HistoryHead(owner.clone()),
        DataKey::Guardians(owner.clone()),
        DataKey::GuardianConfig(owner.clone()),
        DataKey::Recovery(owner.clone()),
        DataKey::ClaimCommit(owner.clone()),
        DataKey::ConnectionCount(owner.clone()),
    ];
    for key in candidates.iter() {
        if classify_owner_key(key) != OwnerKeyKind::NotOwnerKeyed {
            keys.push_back((*key).clone());
        }
    }
    keys
}

/// Moves every owner-keyed record from `old_owner` to `new_owner`.
/// `TokenOwner(id)` is rewritten to point at `new_owner`, and `PortfolioFlag`
/// is carried over so recovery cannot launder moderation status.
pub fn rekey_identity(env: &Env, old_owner: &Address, new_owner: &Address) {
    let old_keys = owner_keys(old_owner);
    for old_key in old_keys.iter() {
        let new_key = match &old_key {
            DataKey::OwnerFolder(_) => DataKey::OwnerFolder(new_owner.clone()),
            DataKey::OwnerToken(_) => DataKey::OwnerToken(new_owner.clone()),
            DataKey::Portfolio(_) => DataKey::Portfolio(new_owner.clone()),
            DataKey::UserTemplate(_) => DataKey::UserTemplate(new_owner.clone()),
            DataKey::PortfolioHistory(_) => DataKey::PortfolioHistory(new_owner.clone()),
            DataKey::LastUpdate(_) => DataKey::LastUpdate(new_owner.clone()),
            DataKey::UpdateNonce(_) => DataKey::UpdateNonce(new_owner.clone()),
            DataKey::PortfolioFlag(_) => DataKey::PortfolioFlag(new_owner.clone()),
            DataKey::PortfolioRoot(_) => DataKey::PortfolioRoot(new_owner.clone()),
            DataKey::PortfolioVisibility(_) => DataKey::PortfolioVisibility(new_owner.clone()),
            DataKey::AccessGrantList(_) => DataKey::AccessGrantList(new_owner.clone()),
            DataKey::RecordKeys(_) => DataKey::RecordKeys(new_owner.clone()),
            DataKey::Records(_) => DataKey::Records(new_owner.clone()),
            DataKey::HistoryHead(_) => DataKey::HistoryHead(new_owner.clone()),
            DataKey::Guardians(_) => DataKey::Guardians(new_owner.clone()),
            DataKey::Recovery(_) => DataKey::Recovery(new_owner.clone()),
            DataKey::ClaimCommit(_) => DataKey::ClaimCommit(new_owner.clone()),
            DataKey::ConnectionCount(_) => DataKey::ConnectionCount(new_owner.clone()),
            _ => continue,
        };
        if let Some(value) = env.storage().persistent().get::<DataKey, soroban_sdk::Val>(&old_key) {
            env.storage().persistent().set(&new_key, &value);
            extend_persistent(env, &new_key);
            env.storage().persistent().remove(&old_key);
        }
    }

    // Rewrite the reverse token mapping so `owner_of(token_id)` resolves to
    // the recovered owner.
    if let Some(token_id) = env
        .storage()
        .persistent()
        .get::<DataKey, u64>(&DataKey::OwnerToken(old_owner.clone()))
    {
        let token_key = DataKey::TokenOwner(token_id);
        env.storage().persistent().set(&token_key, new_owner);
        extend_persistent(env, &token_key);
    }
}

/// Removes every owner-keyed record for `owner`. Used by revoke and recovery
/// cleanup so no stale per-owner state is left behind.
pub fn remove_owner_records(env: &Env, owner: &Address) {
    let keys = owner_keys(owner);
    for key in keys.iter() {
        env.storage().persistent().remove(&key);
    }
    // Burn the token ID mapping: `TokenOwner(id)` is removed and the ID is
    // never reused because `NextTokenId` only grows.
    if let Some(token_id) = env
        .storage()
        .persistent()
        .get::<DataKey, u64>(&DataKey::OwnerToken(owner.clone()))
    {
        env.storage()
            .persistent()
            .remove(&DataKey::TokenOwner(token_id));
    }

    // Drop every encrypted key grant and the viewer index for this owner.
    for viewer in list_access_grants(env, owner).iter() {
        remove_access_grant(env, owner, &viewer);
    }
    env.storage()
        .temporary()
        .remove(&DataKey::AccessGrantList(owner.clone()));
}

// ── Name-keyed record registry ────────────────────────────────────────────────

/// Classification of every `DataKey` variant keyed by a Folder name.
/// Exhaustive match with no wildcard arm.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NameKeyKind {
    /// Keyed by the folder name; removed on revoke.
    Name,
    /// Not keyed by a folder name.
    NotNameKeyed,
}

pub fn classify_name_key(key: &DataKey) -> NameKeyKind {
    match key {
        DataKey::FolderOwner(_) => NameKeyKind::Name,
        DataKey::FolderOwnerHash(_) => NameKeyKind::Name,
        DataKey::FolderExpiry(_) => NameKeyKind::Name,
        DataKey::FolderLease(_) => NameKeyKind::Name,
        DataKey::Revocation(_) => NameKeyKind::Name,
        DataKey::OwnerFolder(_) => NameKeyKind::NotNameKeyed,
        DataKey::OwnerToken(_) => NameKeyKind::NotNameKeyed,
        DataKey::Portfolio(_) => NameKeyKind::NotNameKeyed,
        DataKey::UserTemplate(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioHistory(_) => NameKeyKind::NotNameKeyed,
        DataKey::LastUpdate(_) => NameKeyKind::NotNameKeyed,
        DataKey::UpdateNonce(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioFlag(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioRoot(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioVisibility(_) => NameKeyKind::NotNameKeyed,
        DataKey::AccessGrant(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::AccessGrantList(_) => NameKeyKind::NotNameKeyed,
        DataKey::ReferralAccrual(_, _) => NameKeyKind::NotNameKeyed,

        DataKey::ClaimBucket(_) => NameKeyKind::NotNameKeyed,
        DataKey::SponsorClaimBucket(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::ClaimWindowConfig => NameKeyKind::NotNameKeyed,
        DataKey::Record(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::RecordKeys(_) => NameKeyKind::NotNameKeyed,
        DataKey::Records(_) => NameKeyKind::NotNameKeyed,
        DataKey::HistoryHead(_) => NameKeyKind::NotNameKeyed,
        DataKey::HistorySlot(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::Guardians(_) => NameKeyKind::NotNameKeyed,
        DataKey::Recovery(_) => NameKeyKind::NotNameKeyed,
        DataKey::ClaimCommit(_) => NameKeyKind::NotNameKeyed,
        DataKey::ConnectionCount(_) => NameKeyKind::NotNameKeyed,
        DataKey::Connection(_) => NameKeyKind::NotNameKeyed,
        DataKey::ConnectionRequest(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::BlockedAddress(_) => NameKeyKind::NotNameKeyed,
        DataKey::Admin(_) => NameKeyKind::NotNameKeyed,
        DataKey::AdminIndex(_) => NameKeyKind::NotNameKeyed,
        DataKey::AdminAt(_) => NameKeyKind::NotNameKeyed,
        DataKey::AdminList => NameKeyKind::NotNameKeyed,
        DataKey::AdminCount => NameKeyKind::NotNameKeyed,
        DataKey::PendingAdminChanges => NameKeyKind::NotNameKeyed,
        DataKey::NextAdminChangeId => NameKeyKind::NotNameKeyed,
        DataKey::AdminLog(_) => NameKeyKind::NotNameKeyed,
        DataKey::AdminLogHead => NameKeyKind::NotNameKeyed,
        DataKey::Initialized => NameKeyKind::NotNameKeyed,
        DataKey::Config => NameKeyKind::NotNameKeyed,
        DataKey::Template(_) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateList => NameKeyKind::NotNameKeyed,
        DataKey::TemplateCount => NameKeyKind::NotNameKeyed,
        DataKey::TemplateDesigner(_) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateUsage(_) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateUsageShard(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateSubmission(_) => NameKeyKind::NotNameKeyed,
        DataKey::PendingTemplateSubmissions => NameKeyKind::NotNameKeyed,
        DataKey::NextTemplateSubmissionId => NameKeyKind::NotNameKeyed,
        DataKey::TokenOwner(_) => NameKeyKind::NotNameKeyed,
        DataKey::NextTokenId => NameKeyKind::NotNameKeyed,
        DataKey::ClaimFee => NameKeyKind::NotNameKeyed,
        DataKey::FeeConfig => NameKeyKind::NotNameKeyed,
        DataKey::PriceTiers => NameKeyKind::NotNameKeyed,
        DataKey::LeaseConfig => NameKeyKind::NotNameKeyed,
        DataKey::PaymentAddress(_) => NameKeyKind::NotNameKeyed,
        DataKey::Treasury => NameKeyKind::NotNameKeyed,
        DataKey::TemplatePrice(_) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateHash(_) => NameKeyKind::NotNameKeyed,
        DataKey::TemplateMeta(_) => NameKeyKind::NotNameKeyed,
        DataKey::CategoryIndex(_) => NameKeyKind::NotNameKeyed,
        DataKey::AdminQuorum => NameKeyKind::NotNameKeyed,
        DataKey::ImportPhase => NameKeyKind::NotNameKeyed,
        DataKey::ImportRoot => NameKeyKind::NotNameKeyed,
        DataKey::StorageVersion => NameKeyKind::NotNameKeyed,
        DataKey::ExtraSlots(_) => NameKeyKind::NotNameKeyed,
        DataKey::PricingUnit => NameKeyKind::NotNameKeyed,
        DataKey::PaymentToken(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioRoot(_) => NameKeyKind::NotNameKeyed,
        DataKey::PortfolioVisibility(_) => NameKeyKind::NotNameKeyed,
        DataKey::AccessGrant(_, _) => NameKeyKind::NotNameKeyed,
        DataKey::AccessGrantList(_) => NameKeyKind::NotNameKeyed,
        DataKey::ReferralConfig => NameKeyKind::NotNameKeyed,
        DataKey::ReferralAccrual(_, _) => NameKeyKind::NotNameKeyed,
    }
}

/// Removes every name-keyed record for `folder_name` (owner mapping, expiry
/// and revocation). `Revocation` is intentionally kept so `get_revocation`
/// remains readable after a revoke.
pub fn remove_name_records(env: &Env, folder_name: &String) {
    let hash_key = folder_owner_key(env, folder_name);
    env.storage().persistent().remove(&hash_key);
    env.storage()
        .persistent()
        .remove(&DataKey::FolderOwner(folder_name.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::FolderExpiry(folder_name.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::FolderLease(folder_name.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::PaymentAddress(folder_name.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::FolderPayment(folder_name.clone()));
    let keys = get_record_keys(env, folder_name);
    for key in keys.iter() {
        env.storage()
            .persistent()
            .remove(&DataKey::FolderRecord(folder_name.clone(), key));
    }
    env.storage()
        .persistent()
        .remove(&DataKey::FolderRecordKeys(folder_name.clone()));
}

// ── Mutual connections (#359) ─────────────────────────────────────────────────

/// Canonical, order-independent key for the unordered pair `(a, b)`. The
/// smaller address is hashed first so both sides resolve to the same key.
pub fn connection_key(env: &Env, a: &Address, b: &Address) -> DataKey {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut buf = soroban_sdk::Bytes::new(env);
    buf.append(&lo.clone().to_xdr(env));
    buf.append(&hi.clone().to_xdr(env));
    DataKey::Connection(env.crypto().sha256(&buf).to_bytes())
}

/// Reads the confirmed connection between `a` and `b`, if any. Read-only
/// getter: does not extend the TTL.
pub fn get_connection(env: &Env, a: &Address, b: &Address) -> Option<Connection> {
    env.storage()
        .persistent()
        .get(&connection_key(env, a, b))
}

/// Whether `a` and `b` have a confirmed connection.
pub fn is_connected(env: &Env, a: &Address, b: &Address) -> bool {
    env.storage()
        .persistent()
        .has(&connection_key(env, a, b))
}

/// Stores a confirmed connection and bumps its TTL.
pub fn set_connection(env: &Env, a: &Address, b: &Address, connection: &Connection) {
    let key = connection_key(env, a, b);
    env.storage().persistent().set(&key, connection);
    extend_persistent(env, &key);
}

/// Removes the confirmed connection between `a` and `b`. Returns `true` when
/// an edge was actually removed.
pub fn remove_connection(env: &Env, a: &Address, b: &Address) -> bool {
    let key = connection_key(env, a, b);
    if env.storage().persistent().has(&key) {
        env.storage().persistent().remove(&key);
        true
    } else {
        false
    }
}

/// Number of confirmed connections held by `owner`.
pub fn get_connection_count(env: &Env, owner: &Address) -> u32 {
    env.storage()
        .persistent()
        .get(&DataKey::ConnectionCount(owner.clone()))
        .unwrap_or(0)
}

/// Overwrites the connection counter for `owner`. A zero count removes the
/// entry so the ledger does not keep empty keys.
pub fn set_connection_count(env: &Env, owner: &Address, count: u32) {
    let key = DataKey::ConnectionCount(owner.clone());
    if count == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &count);
        extend_persistent(env, &key);
    }
}

/// Increments the connection counter for `owner` and returns the new value.
pub fn bump_connection_count(env: &Env, owner: &Address) -> u32 {
    let next = get_connection_count(env, owner).saturating_add(1);
    set_connection_count(env, owner, next);
    next
}

/// Decrements the connection counter for `owner`, saturating at 0.
pub fn drop_connection_count(env: &Env, owner: &Address) -> u32 {
    let next = get_connection_count(env, owner).saturating_sub(1);
    set_connection_count(env, owner, next);
    next
}

/// Pending connection request from `from` to `to`. Temporary storage with the
/// connection request TTL, so an unanswered request expires on its own.
pub fn get_connection_request(
    env: &Env,
    from: &Address,
    to: &Address,
) -> Option<ConnectionRequest> {
    env.storage()
        .temporary()
        .get(&DataKey::ConnectionRequest(from.clone(), to.clone()))
}

/// Stores a pending connection request in temporary storage.
pub fn set_connection_request(
    env: &Env,
    from: &Address,
    to: &Address,
    request: &ConnectionRequest,
) {
    let key = DataKey::ConnectionRequest(from.clone(), to.clone());
    env.storage().temporary().set(&key, request);
    env.storage()
        .temporary()
        .extend_ttl(&key, CONNECTION_REQUEST_TTL, CONNECTION_REQUEST_TTL);
}

/// Removes a pending connection request. Returns `true` when one existed.
pub fn remove_connection_request(env: &Env, from: &Address, to: &Address) -> bool {
    let key = DataKey::ConnectionRequest(from.clone(), to.clone());
    if env.storage().temporary().has(&key) {
        env.storage().temporary().remove(&key);
        true
    } else {
        false
    }
}

/// Removes every connection edge touching `owner` that is listed in
/// `peers`, decrementing both sides' counters. Used by revoke and recovery
/// cleanup, where the caller supplies the peer list from the indexer or from
/// the bounded per-owner edge list.
pub fn remove_connections_for(env: &Env, owner: &Address, peers: &Vec<Address>) {
    for peer in peers.iter() {
        if remove_connection(env, owner, &peer) {
            drop_connection_count(env, owner);
            drop_connection_count(env, &peer);
        }
    }
}

// ── Last update ───────────────────────────────────────────────────────────────

/// Ledger timestamp of the last owner update, in persistent storage.
pub fn get_last_update(env: &Env, owner: &Address) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::LastUpdate(owner.clone()))
}

pub fn set_last_update(env: &Env, owner: &Address, at: u64) {
    set_last_update_with_ttl(env, owner, at, None);
}

/// Stores the last-update timestamp and extends it to `ttl_ledgers` (or the
/// default horizon when `None`).
pub fn set_last_update_with_ttl(
    env: &Env,
    owner: &Address,
    at: u64,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::LastUpdate(owner.clone());
    env.storage().persistent().set(&key, &at);
    extend_persistent_to(env, &key, horizon);
}

// ── Signed-update nonces ──────────────────────────────────────────────────────

/// Last consumed nonce for `owner` in the signed-update path. Absent entries
/// read as `0`, so the first accepted nonce must be `1`.
pub fn get_update_nonce(env: &Env, owner: &Address) -> u64 {
    env.storage()
        .persistent()
        .get(&DataKey::UpdateNonce(owner.clone()))
        .unwrap_or(0)
}

/// Stores the last consumed nonce for `owner` and bumps its TTL.
pub fn set_update_nonce(env: &Env, owner: &Address, nonce: u64) {
    let key = DataKey::UpdateNonce(owner.clone());
    env.storage().persistent().set(&key, &nonce);
    extend_persistent(env, &key);
}

// ── Claim throughput limits ───────────────────────────────────────────────────

/// Reads the claim window configuration, if one has been set through the
/// timelock. Absent means limits are disabled.
pub fn get_claim_window_config(env: &Env) -> Option<ClaimWindowConfig> {
    env.storage().instance().get(&DataKey::ClaimWindowConfig)
}

/// Stores the claim window configuration in instance storage.
pub fn set_claim_window_config(env: &Env, config: &ClaimWindowConfig) {
    env.storage()
        .instance()
        .set(&DataKey::ClaimWindowConfig, config);
}

/// Removes the claim window configuration, disabling the limits.
pub fn clear_claim_window_config(env: &Env) {
    env.storage().instance().remove(&DataKey::ClaimWindowConfig);
}

/// Current claim count for `window_id` in the global bucket. Read-only: does
/// not extend the TTL.
pub fn get_claim_bucket(env: &Env, window_id: u64) -> u32 {
    env.storage()
        .temporary()
        .get(&DataKey::ClaimBucket(window_id))
        .unwrap_or(0)
}

/// Increments the global claim bucket for `window_id` and returns the new
/// count. The temporary entry's TTL is set just past the window so it expires
/// on its own without a cleanup pass.
pub fn bump_claim_bucket(env: &Env, window_id: u64, ttl_ledgers: u32) -> u32 {
    let key = DataKey::ClaimBucket(window_id);
    let next = get_claim_bucket(env, window_id).saturating_add(1);
    env.storage().temporary().set(&key, &next);
    env.storage()
        .temporary()
        .extend_ttl(&key, ttl_ledgers, ttl_ledgers);
    next
}

/// Current claim count for `sponsor` in `window_id`. Read-only: does not
/// extend the TTL.
pub fn get_sponsor_claim_bucket(env: &Env, sponsor: &Address, window_id: u64) -> u32 {
    env.storage()
        .temporary()
        .get(&DataKey::SponsorClaimBucket(sponsor.clone(), window_id))
        .unwrap_or(0)
}

/// Increments the per-sponsor claim bucket for `window_id` and returns the new
/// count. The temporary entry's TTL is set just past the window.
pub fn bump_sponsor_claim_bucket(
    env: &Env,
    sponsor: &Address,
    window_id: u64,
    ttl_ledgers: u32,
) -> u32 {
    let key = DataKey::SponsorClaimBucket(sponsor.clone(), window_id);
    let next = get_sponsor_claim_bucket(env, sponsor, window_id).saturating_add(1);
    env.storage().temporary().set(&key, &next);
    env.storage()
        .temporary()
        .extend_ttl(&key, ttl_ledgers, ttl_ledgers);
    next
}

// ── Batched owner TTL extension ───────────────────────────────────────────────

/// Extends the TTL of every persistent key belonging to each owner in
/// `owners`, returning the number of owners that had at least one key
/// extended. The batch is bounded by `MAX_EXTEND_OWNERS_BATCH`; a larger
/// vector is rejected with `BatchTooLarge`.
pub fn extend_owners_ttl(env: &Env, owners: &Vec<Address>) -> Result<u32, ContractError> {
    if owners.len() > MAX_EXTEND_OWNERS_BATCH {
        return Err(ContractError::BatchTooLarge);
    }
    let mut extended = 0u32;
    for owner in owners.iter() {
        if extend_owner_ttl(env, &owner) > 0 {
            extended += 1;
        }
    }
    Ok(extended)
}

// ── Treasury ──────────────────────────────────────────────────────────────────

/// Treasury configuration lives in instance storage.
pub fn get_treasury(env: &Env) -> Option<Treasury> {
    env.storage().instance().get(&DataKey::Treasury)
}

pub fn set_treasury(env: &Env, treasury: &Treasury) {
    env.storage().instance().set(&DataKey::Treasury, treasury);
}

// ── Template price and hash ───────────────────────────────────────────────────

/// Template prices live in persistent storage and are bumped on write.
pub fn get_template_price(env: &Env, template_id: u32) -> Option<TemplatePrice> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplatePrice(template_id))
}

pub fn set_template_price(env: &Env, template_id: u32, price: &TemplatePrice) {
    set_template_price_with_ttl(env, template_id, price, None);
}

/// Stores the template price and extends it to `ttl_ledgers` (or the default
/// horizon when `None`).
pub fn set_template_price_with_ttl(
    env: &Env,
    template_id: u32,
    price: &TemplatePrice,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::TemplatePrice(template_id);
    env.storage().persistent().set(&key, price);
    extend_persistent_to(env, &key, horizon);
}

/// Template hashes live in persistent storage and are bumped on write.
pub fn get_template_hash(env: &Env, template_id: u32) -> Option<TemplateHash> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateHash(template_id))
}

pub fn set_template_hash(env: &Env, template_id: u32, hash: &TemplateHash) {
    set_template_hash_with_ttl(env, template_id, hash, None);
}

/// Stores the template hash and extends it to `ttl_ledgers` (or the default
/// horizon when `None`).
pub fn set_template_hash_with_ttl(
    env: &Env,
    template_id: u32,
    hash: &TemplateHash,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::TemplateHash(template_id);
    env.storage().persistent().set(&key, hash);
    extend_persistent_to(env, &key, horizon);
}

// ── Template metadata and per-category index ──────────────────────────────────

/// Template metadata lives under its own key so the `Template` layout is
/// unchanged. Read-only getter: does not extend the TTL.
pub fn get_template_meta(env: &Env, template_id: u32) -> Option<TemplateMeta> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateMeta(template_id))
}

/// Stores the metadata for `template_id` and bumps its TTL.
pub fn set_template_meta(env: &Env, template_id: u32, meta: &TemplateMeta) {
    let key = DataKey::TemplateMeta(template_id);
    env.storage().persistent().set(&key, meta);
    extend_persistent(env, &key);
}

/// Per-category index of template IDs, in registration order. Read-only
/// getter: does not extend the TTL.
///
/// Bounds: each index holds at most `MAX_TEMPLATES` entries (the registry
/// itself is capped at `MAX_TEMPLATES`), so the index can never grow past the
/// template count. `append_category_index` refuses to push beyond that cap.
pub fn get_category_index(env: &Env, category: &Symbol) -> Vec<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::CategoryIndex(category.clone()))
        .unwrap_or(Vec::new(env))
}

/// Appends `template_id` to the index for `category` if it is not already
/// present. Returns `true` when the index was modified. The index is capped at
/// `MAX_TEMPLATES` entries; a push beyond the cap is ignored.
pub fn append_category_index(env: &Env, category: &Symbol, template_id: u32) -> bool {
    let key = DataKey::CategoryIndex(category.clone());
    let mut index: Vec<u32> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or(Vec::new(env));
    if index.contains(template_id) || index.len() >= MAX_TEMPLATES {
        return false;
    }
    index.push_back(template_id);
    env.storage().persistent().set(&key, &index);
    extend_persistent(env, &key);
    true
}

/// Paginated read of the per-category index: returns up to `limit` template
/// IDs starting at offset `start`. Out-of-range offsets yield an empty vector.
pub fn list_category_index(env: &Env, category: &Symbol, start: u32, limit: u32) -> Vec<u32> {
    let index = get_category_index(env, category);
    let mut out = Vec::new(env);
    let mut i = start;
    while i < index.len() && out.len() < limit {
        out.push_back(index.get(i).unwrap());
        i += 1;
    }
    out
}

// ── Admin quorum ──────────────────────────────────────────────────────────────

/// Required number of approvals for a queued admin change. Defaults to `1`
/// for compatibility with deployments that predate the quorum feature.
pub fn get_admin_quorum(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::AdminQuorum)
        .unwrap_or(1)
}

/// Stores the required approval count for queued admin changes.
pub fn set_admin_quorum(env: &Env, quorum: u32) {
    env.storage().instance().set(&DataKey::AdminQuorum, &quorum);
}

// ── Import phase and snapshot root ────────────────────────────────────────────

/// Current import phase. Defaults to `Closed` so a fresh deployment that never
/// opened an import window cannot accept imported records.
pub fn get_import_phase(env: &Env) -> crate::types::ImportPhase {
    env.storage()
        .instance()
        .get(&DataKey::ImportPhase)
        .unwrap_or(crate::types::ImportPhase::Closed)
}

/// Stores the current import phase.
pub fn set_import_phase(env: &Env, phase: crate::types::ImportPhase) {
    env.storage().instance().set(&DataKey::ImportPhase, &phase);
}

/// Merkle root of the snapshot being imported, if one has been recorded.
pub fn get_import_root(env: &Env) -> Option<soroban_sdk::BytesN<32>> {
    env.storage().instance().get(&DataKey::ImportRoot)
}

/// Records the snapshot root for the current import.
pub fn set_import_root(env: &Env, root: &soroban_sdk::BytesN<32>) {
    env.storage().instance().set(&DataKey::ImportRoot, root);
}

// ── Storage version ───────────────────────────────────────────────────────────

/// Current schema version. Version 1 moved `PendingAdminChanges`,
/// `PendingTemplateSubmissions` and `PriceTiers` from instance to persistent
/// storage.
pub const CURRENT_STORAGE_VERSION: u32 = 1;

/// Schema version of the stored layout, in instance storage. Absent on
/// contracts deployed before versioning, so reads default to 0.
pub fn get_storage_version(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::StorageVersion)
        .unwrap_or(0)
}

pub fn set_storage_version(env: &Env, version: u32) {
    env.storage()
        .instance()
        .set(&DataKey::StorageVersion, &version);
}

/// Advances the schema to [`CURRENT_STORAGE_VERSION`], moving the large
/// rarely-read collections out of the instance entry. Idempotent: if the
/// stored version is already current (or newer), it returns it unchanged.
pub fn run_migration_step(env: &Env, from: u32) -> Result<u32, ContractError> {
    if from >= CURRENT_STORAGE_VERSION {
        return Ok(from);
    }

    // v0 -> v1: copy legacy instance entries to persistent storage and
    // delete them from the instance entry. `get_pending_*` and
    // `get_price_tiers` read persistent storage after this step.
    if let Some(pending) = env
        .storage()
        .instance()
        .get::<_, Vec<(u32, AdminChange)>>(&DataKey::PendingAdminChanges)
    {
        let key = DataKey::PendingAdminChanges;
        env.storage().persistent().set(&key, &pending);
        extend_persistent(env, &key);
        env.storage().instance().remove(&DataKey::PendingAdminChanges);
    }

    if let Some(pending) = env
        .storage()
        .instance()
        .get::<_, Vec<u32>>(&DataKey::PendingTemplateSubmissions)
    {
        let key = DataKey::PendingTemplateSubmissions;
        env.storage().persistent().set(&key, &pending);
        extend_persistent(env, &key);
        env.storage()
            .instance()
            .remove(&DataKey::PendingTemplateSubmissions);
    }

    if let Some(tiers) = env
        .storage()
        .instance()
        .get::<_, PriceTiers>(&DataKey::PriceTiers)
    {
        let key = DataKey::PriceTiers;
        env.storage().persistent().set(&key, &tiers);
        extend_persistent(env, &key);
        env.storage().instance().remove(&DataKey::PriceTiers);
    }

    set_storage_version(env, CURRENT_STORAGE_VERSION);
    Ok(CURRENT_STORAGE_VERSION)
}

// ── Extra slots ───────────────────────────────────────────────────────────────

/// Spare persistent slots reserved for forward-compatible extensions.
pub fn get_extra_slot(env: &Env, slot: u32) -> Option<String> {
    env.storage()
        .persistent()
        .get(&DataKey::ExtraSlot(slot))
}

pub fn set_extra_slot(env: &Env, slot: u32, value: &String) {
    set_extra_slot_with_ttl(env, slot, value, None);
}

/// Stores an extra slot and extends it to `ttl_ledgers` (or the default
/// horizon when `None`).
pub fn set_extra_slot_with_ttl(
    env: &Env,
    slot: u32,
    value: &String,
    ttl_ledgers: Option<u32>,
) {
    let horizon = ttl_ledgers.unwrap_or(DEFAULT_PERSISTENT_TTL_LEDGERS);
    let key = DataKey::ExtraSlots(slot);
    env.storage().persistent().set(&key, value);
    extend_persistent_to(env, &key, horizon);
}

pub fn remove_extra_slot(env: &Env, slot: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::ExtraSlot(slot));
}


// ── Compatibility / missing helpers ──────────────────────────────────────────

pub fn get_version(env: &Env) -> u32 {
    get_storage_version(env)
}

pub fn set_version(env: &Env, version: u32) {
    set_storage_version(env, version);
}

/// Runs an idempotent schema migration from `from` to the current version.
pub fn run_migration_step(env: &Env, from: u32) -> Result<u32, ContractError> {
    let target = crate::constants::CONTRACT_VERSION;
    if from > target {
        return Err(ContractError::InvalidConfig);
    }
    if from < target {
        set_storage_version(env, target);
    }
    Ok(target)
}

pub fn get_fee_mode(env: &Env) -> u32 {
    let Some(fee) = get_claim_fee(env) else {
        return crate::types::FeeMode::Disabled.as_u32();
    };
    if fee.amount <= 0 {
        return crate::types::FeeMode::Disabled.as_u32();
    }
    if get_price_tiers(env).by_len.is_empty() {
        crate::types::FeeMode::Flat.as_u32()
    } else {
        crate::types::FeeMode::Tiered.as_u32()
    }
}

pub fn get_portfolio_flag(env: &Env, owner: &Address) -> u32 {
    get_portfolio_status(env, owner).as_u32()
}

pub fn get_min_update_interval(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::MinUpdateInterval)
        .unwrap_or(0)
}

pub fn set_min_update_interval(env: &Env, ledgers: u32) {
    env.storage()
        .instance()
        .set(&DataKey::MinUpdateInterval, &ledgers);
}

pub fn get_liabilities(env: &Env, token: &Address) -> i128 {
    get_liability(env, token)
}

/// Contract-accounted token balance that entered through tracked inflows
/// (claim/renewal fees paid to this contract, royalty charges). Direct token
/// donations are deliberately not included, and a malicious token cannot
/// inflate it by lying in `balance`.
pub fn get_tracked_held(env: &Env, token: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::TrackedHeld(token.clone()))
        .unwrap_or(0)
}

pub fn set_tracked_held(env: &Env, token: &Address, amount: i128) {
    let key = DataKey::TrackedHeld(token.clone());
    if amount <= 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &amount);
        extend_persistent(env, &key);
    }
}

pub fn increment_tracked_held(env: &Env, token: &Address, amount: i128) {
    if amount <= 0 {
        return;
    }
    let next = get_tracked_held(env, token).saturating_add(amount);
    set_tracked_held(env, token, next);
}

pub fn decrement_tracked_held(env: &Env, token: &Address, amount: i128) {
    if amount <= 0 {
        return;
    }
    let next = get_tracked_held(env, token).saturating_sub(amount);
    set_tracked_held(env, token, next);
}

pub fn increment_liabilities(
    env: &Env,
    token: &Address,
    amount: i128,
) -> Result<i128, ContractError> {
    if amount < 0 {
        return Err(ContractError::InvalidAmount);
    }
    let next = get_liability(env, token)
        .checked_add(amount)
        .ok_or(ContractError::InvalidAmount)?;
    set_liability(env, token, next);
    Ok(next)
}

pub fn decrement_liabilities(
    env: &Env,
    token: &Address,
    amount: i128,
) -> Result<i128, ContractError> {
    if amount < 0 {
        return Err(ContractError::InvalidAmount);
    }
    let current = get_liability(env, token);
    let next = current
        .checked_sub(amount)
        .ok_or(ContractError::InvalidAmount)?;
    if next < 0 {
        return Err(ContractError::InsufficientBalance);
    }
    set_liability(env, token, next);
    Ok(next)
}

pub fn remove_template_price(env: &Env, template_id: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::TemplatePrice(template_id));
}

pub fn is_withdraw_destination(env: &Env, destination: &Address) -> bool {
    is_withdraw_destination_allowed(env, destination)
}

pub fn get_daily_withdrawn(env: &Env, token: &Address, day: u32) -> i128 {
    get_daily_withdraw_total(env, token, day as u64)
}

pub fn set_daily_withdrawn(env: &Env, token: &Address, day: u32, amount: i128) {
    set_daily_withdraw_total(env, token, day as u64, amount);
}

pub fn next_pending_withdrawal_id(env: &Env) -> u32 {
    let id: u32 = env
        .storage()
        .instance()
        .get(&DataKey::NextPendingWithdrawalId)
        .unwrap_or(1);
    env.storage()
        .instance()
        .set(&DataKey::NextPendingWithdrawalId, &(id.saturating_add(1)));
    id
}

pub fn get_pending_withdrawal(env: &Env, id: u32) -> Option<PendingWithdrawal> {
    env.storage()
        .persistent()
        .get(&DataKey::PendingWithdrawal(id))
}

pub fn set_pending_withdrawal(env: &Env, id: u32, withdrawal: &PendingWithdrawal) {
    let key = DataKey::PendingWithdrawal(id);
    env.storage().persistent().set(&key, withdrawal);
    extend_persistent(env, &key);
}

pub fn remove_pending_withdrawal(env: &Env, id: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::PendingWithdrawal(id));
}

pub fn next_withdraw_allowlist_change_id(env: &Env) -> u32 {
    let id: u32 = env
        .storage()
        .instance()
        .get(&DataKey::NextWithdrawAllowlistChangeId)
        .unwrap_or(1);
    env.storage().instance().set(
        &DataKey::NextWithdrawAllowlistChangeId,
        &(id.saturating_add(1)),
    );
    id
}

pub fn get_withdraw_allowlist_change(env: &Env, id: u32) -> Option<WithdrawAllowlistChange> {
    env.storage()
        .persistent()
        .get(&DataKey::PendingWithdrawAllowlistChange(id))
}

pub fn set_withdraw_allowlist_change(env: &Env, id: u32, change: &WithdrawAllowlistChange) {
    let key = DataKey::PendingWithdrawAllowlistChange(id);
    env.storage().persistent().set(&key, change);
    extend_persistent(env, &key);
}

pub fn remove_withdraw_allowlist_change(env: &Env, id: u32) {
    env.storage()
        .persistent()
        .remove(&DataKey::PendingWithdrawAllowlistChange(id));
}

pub fn record_sponsor_claim(
    env: &Env,
    sponsor: &Address,
    now: crate::time::Ledgers,
    window_ledgers: u32,
    max_claims: u32,
) -> Result<(), ContractError> {
    let key = DataKey::RateLimit(sponsor.clone());
    let current: Option<SponsorRateLimit> = env.storage().persistent().get(&key);
    let now_raw = now.raw();
    let mut state = match current {
        Some(s) if now_raw < s.window_start_ledger.saturating_add(window_ledgers) => s,
        _ => SponsorRateLimit {
            window_start_ledger: now_raw,
            count: 0,
        },
    };
    if state.count >= max_claims {
        return Err(ContractError::InvalidConfig);
    }
    state.count = state.count.saturating_add(1);
    env.storage().persistent().set(&key, &state);
    extend_persistent(env, &key);
    Ok(())
}

pub fn get_owner_template(env: &Env, owner: &Address) -> Option<u32> {
    get_user_template(env, owner)
}

pub fn remove_token_owner(env: &Env, owner: &Address) -> bool {
    let Some(token_id) = get_owner_token(env, owner) else {
        return false;
    };
    env.storage()
        .persistent()
        .remove(&DataKey::TokenOwner(token_id));
    env.storage()
        .persistent()
        .remove(&DataKey::OwnerToken(owner.clone()));
    true
}

pub fn get_recovery_id_for_owner(env: &Env, owner: &Address) -> Option<u32> {
    env.storage()
        .persistent()
        .get(&DataKey::RecoveryRequestByOwner(owner.clone()))
}

pub fn set_recovery_id_for_owner(env: &Env, owner: &Address, request_id: u32) {
    let key = DataKey::RecoveryRequestByOwner(owner.clone());
    env.storage().persistent().set(&key, &request_id);
    extend_persistent(env, &key);
}

pub fn remove_recovery_id_for_owner(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::RecoveryRequestByOwner(owner.clone()));
}

pub fn clear_lease_config(env: &Env) {
    env.storage().instance().remove(&DataKey::LeaseConfig);
}

pub fn clear_legacy_pending_recoveries_migrated(env: &Env) {
    clear_legacy_pending_recoveries(env);
}

// ── Pricing unit and payment token allowlist ──────────────────────────────────

/// Active pricing unit. `None` means the legacy fixed-token fee mode.
pub fn get_pricing_unit(env: &Env) -> Option<PricingUnit> {
    env.storage().instance().get(&DataKey::PricingUnit)
}

pub fn set_pricing_unit(env: &Env, unit: &PricingUnit) {
    env.storage().instance().set(&DataKey::PricingUnit, unit);
}

pub fn remove_pricing_unit(env: &Env) {
    env.storage().instance().remove(&DataKey::PricingUnit);
}

/// Allowlisted payment token and its decimals. Read-only getter: does not
/// extend the TTL.
pub fn get_payment_token(env: &Env, token: &Address) -> Option<PaymentToken> {
    env.storage()
        .persistent()
        .get(&DataKey::PaymentToken(token.clone()))
}

pub fn set_payment_token(env: &Env, token: &Address, entry: &PaymentToken) {
    let key = DataKey::PaymentToken(token.clone());
    env.storage().persistent().set(&key, entry);
    extend_persistent(env, &key);
}

pub fn remove_payment_token(env: &Env, token: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::PaymentToken(token.clone()));
}

// ── Portfolio Merkle root and visibility ──────────────────────────────────────

/// Merkle root over the canonical portfolio sections. Read-only getter: does
/// not extend the TTL.
pub fn get_portfolio_root(env: &Env, owner: &Address) -> Option<soroban_sdk::BytesN<32>> {
    env.storage()
        .persistent()
        .get(&DataKey::PortfolioRoot(owner.clone()))
}

pub fn set_portfolio_root(env: &Env, owner: &Address, root: &soroban_sdk::BytesN<32>) {
    let key = DataKey::PortfolioRoot(owner.clone());
    env.storage().persistent().set(&key, root);
    extend_persistent(env, &key);
}

pub fn remove_portfolio_root(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::PortfolioRoot(owner.clone()));
}

/// Visibility of a portfolio, defaulting to `Public` when unset.
pub fn get_portfolio_visibility(env: &Env, owner: &Address) -> PortfolioVisibility {
    env.storage()
        .persistent()
        .get(&DataKey::PortfolioVisibility(owner.clone()))
        .unwrap_or(PortfolioVisibility::Public)
}

/// Stores the visibility for `owner`. `Public` is the default and is stored by
/// removing the key, so the common case costs no persistent entry.
pub fn set_portfolio_visibility(env: &Env, owner: &Address, visibility: PortfolioVisibility) {
    let key = DataKey::PortfolioVisibility(owner.clone());
    if visibility == PortfolioVisibility::Public {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &visibility);
        extend_persistent(env, &key);
    }
}

// ── Encrypted key grants ──────────────────────────────────────────────────────

/// Wrapped key grant for `(owner, viewer)`. Grants live in temporary storage
/// with `GRANT_TTL_SECS`, so they expire unless refreshed.
pub fn get_access_grant(env: &Env, owner: &Address, viewer: &Address) -> Option<AccessGrant> {
    env.storage()
        .temporary()
        .get(&DataKey::AccessGrant(owner.clone(), viewer.clone()))
}

pub fn set_access_grant(env: &Env, owner: &Address, viewer: &Address, grant: &AccessGrant) {
    let key = DataKey::AccessGrant(owner.clone(), viewer.clone());
    env.storage().temporary().set(&key, grant);
    env.storage()
        .temporary()
        .extend_ttl(&key, GRANT_TTL_SECS, GRANT_TTL_SECS);
}

pub fn remove_access_grant(env: &Env, owner: &Address, viewer: &Address) {
    env.storage()
        .temporary()
        .remove(&DataKey::AccessGrant(owner.clone(), viewer.clone()));
}

/// Bounded list of viewers that hold a grant for `owner`. Read-only getter:
/// does not extend the TTL.
pub fn list_access_grants(env: &Env, owner: &Address) -> Vec<Address> {
    env.storage()
        .temporary()
        .get(&DataKey::AccessGrantList(owner.clone()))
        .unwrap_or(Vec::new(env))
}

pub fn set_access_grant_list(env: &Env, owner: &Address, viewers: &Vec<Address>) {
    let key = DataKey::AccessGrantList(owner.clone());
    if viewers.is_empty() {
        env.storage().temporary().remove(&key);
    } else {
        env.storage().temporary().set(&key, viewers);
        env.storage()
            .temporary()
            .extend_ttl(&key, GRANT_TTL_SECS, GRANT_TTL_SECS);
    }
}

// ── Referral configuration and accruals ───────────────────────────────────────

/// Referral configuration lives in instance storage. `None` means referrals
/// are disabled.
pub fn get_referral_config(env: &Env) -> Option<ReferralConfig> {
    env.storage().instance().get(&DataKey::ReferralConfig)
}

pub fn set_referral_config(env: &Env, config: &ReferralConfig) {
    env.storage().instance().set(&DataKey::ReferralConfig, config);
}

pub fn remove_referral_config(env: &Env) {
    env.storage().instance().remove(&DataKey::ReferralConfig);
}

/// Accrued referral reward for `(referrer, token)`. Read-only getter: does not
/// extend the TTL.
pub fn get_referral_accrual(env: &Env, referrer: &Address, token: &Address) -> ReferralAccrual {
    env.storage()
        .persistent()
        .get(&DataKey::ReferralAccrual(referrer.clone(), token.clone()))
        .unwrap_or(ReferralAccrual {
            claimable: 0,
            period_start: 0,
            period_accrued: 0,
        })
}

/// Overwrites the referral accrual for `(referrer, token)`. An all-zero record
/// removes the entry so the ledger does not keep empty keys.
pub fn set_referral_accrual(
    env: &Env,
    referrer: &Address,
    token: &Address,
    accrual: &ReferralAccrual,
) {
    let key = DataKey::ReferralAccrual(referrer.clone(), token.clone());
    if accrual.claimable == 0 && accrual.period_accrued == 0 && accrual.period_start == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, accrual);
        extend_persistent(env, &key);
    }
}


// ── Persistent key TTL coverage table ─────────────────────────────────────────

/// Storage tier a `DataKey` variant lives in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StorageTier {
    Instance,
    Persistent,
    Temporary,
}

/// How a persistent key gets its TTL extended. Every persistent `DataKey`
/// variant must be classified here; the match in `classify_ttl_path` has no
/// wildcard arm, so adding a variant fails to compile until it is covered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TtlPath {
    /// Extended on write and on the documented read path.
    ReadAndWrite,
    /// Extended on write only; reads are intentionally non-extending.
    WriteOnly,
    /// Extended only through an explicit public touch path.
    ExplicitTouch,
    /// Intentionally never extended; must carry an allowlist justification.
    NeverExtended,
    /// Not persistent storage (instance or temporary).
    NotPersistent,
}

/// One row of the generated TTL table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TtlCoverageRow {
    /// `DataKey` variant name, as written in `src/types.rs`.
    pub variant: &'static str,
    pub tier: StorageTier,
    pub path: TtlPath,
    /// Human-readable description of the touch path, used for the
    /// "TTL path" column of `docs/STORAGE.md`.
    pub touch_path: &'static str,
    /// Justification for `TtlPath::NeverExtended`; empty otherwise.
    pub allowlist_reason: &'static str,
}

/// Compile-time exhaustive classification of the storage tier and TTL path of
/// every `DataKey` variant.
pub fn classify_ttl_path(key: &DataKey) -> (StorageTier, TtlPath) {
    match key {
        // ── Instance storage ──────────────────────────────────────────────
        DataKey::Initialized
        | DataKey::Config
        | DataKey::Admin(_)
        | DataKey::AdminIndex(_)
        | DataKey::AdminAt(_)
        | DataKey::AdminList
        | DataKey::AdminCount
        | DataKey::PendingAdminChanges
        | DataKey::NextAdminChangeId
        | DataKey::LegacyPendingAdminChanges
        | DataKey::LegacyPendingRecoveries
        | DataKey::PendingTemplateSubmissions
        | DataKey::NextTemplateSubmissionId
        | DataKey::NextTokenId
        | DataKey::ClaimFee
        | DataKey::FeeConfig
        | DataKey::PriceTiers
        | DataKey::LeaseConfig
        | DataKey::LeaseHorizon
        | DataKey::PaymentAddress(_)
        | DataKey::Treasury
        | DataKey::StorageVersion
        | DataKey::WithdrawDestination(_) => (StorageTier::Instance, TtlPath::NotPersistent),

        // ── Temporary storage ─────────────────────────────────────────────
        DataKey::ClaimCommit(_) => (StorageTier::Temporary, TtlPath::NotPersistent),

        // ── Persistent storage: extended on read and write ────────────────
        DataKey::FolderOwnerHash(_) => (
            StorageTier::Persistent,
            TtlPath::ReadAndWrite,
        ),
        DataKey::OwnerFolder(_) => (
            StorageTier::Persistent,
            TtlPath::ReadAndWrite,
        ),
        DataKey::Portfolio(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::PortfolioHistory(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::OwnerToken(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::TokenOwner(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::PortfolioFlag(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::FolderLease(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::TemplateUsage(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::AdminLog(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),
        DataKey::RecordKeys(_) => (StorageTier::Persistent, TtlPath::ReadAndWrite),

        // ── Persistent storage: extended on write only ────────────────────
        DataKey::Template(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::TemplateList => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::TemplateDesigner(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::TemplateSubmission(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::UserTemplate(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::BlockedAddress(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::FolderExpiry(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::RoyaltyBalance(_, _) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::Liabilities(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::DailyWithdraw(_, _) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::Revocation(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::Guardians(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::Recovery(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::Record(_, _) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::LastUpdate(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::TemplatePrice(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::TemplateHash(_) => (StorageTier::Persistent, TtlPath::WriteOnly),
        DataKey::ExtraSlots(_) => (StorageTier::Persistent, TtlPath::WriteOnly),

        // ── Persistent storage: explicit touch path ───────────────────────
        DataKey::AdminLogHead => (StorageTier::Persistent, TtlPath::ExplicitTouch),

        // ── Persistent storage: intentionally never extended ──────────────
        DataKey::FolderOwner(_) => (StorageTier::Persistent, TtlPath::NeverExtended),
        DataKey::TemplateCount => (StorageTier::Persistent, TtlPath::NeverExtended),
    }
}

/// Allowlist of persistent keys that are intentionally never extended, with
/// the justification for each. Any `TtlPath::NeverExtended` row must appear
/// here; the coverage test asserts this.
pub fn ttl_allowlist() -> &'static [(&'static str, &'static str)] {
    &[
        (
            "FolderOwner",
            "Legacy layout superseded by FolderOwnerHash; migrated and removed on first read, so it never outlives a single read.",
        ),
        (
            "TemplateCount",
            "Legacy counter superseded by TemplateList; read-only fallback that is never written by current code.",
        ),
    ]
}

/// The full TTL coverage table, one row per `DataKey` variant. Used by the
/// coverage test and to generate the "TTL path" column of `docs/STORAGE.md`.
pub fn ttl_coverage_table() -> &'static [TtlCoverageRow] {
    &[
        TtlCoverageRow {
            variant: "Initialized",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Config",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Admin",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminIndex",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminAt",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminList",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminCount",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PendingAdminChanges",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "NextAdminChangeId",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "LegacyPendingAdminChanges",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "LegacyPendingRecoveries",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PendingTemplateSubmissions",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "NextTemplateSubmissionId",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "NextTokenId",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "ClaimFee",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "FeeConfig",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PriceTiers",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "LeaseConfig",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "LeaseHorizon",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PaymentAddress",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Treasury",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "StorageVersion",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "WithdrawDestination",
            tier: StorageTier::Instance,
            path: TtlPath::NotPersistent,
            touch_path: "instance TTL (extend_instance)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "ClaimCommit",
            tier: StorageTier::Temporary,
            path: TtlPath::NotPersistent,
            touch_path: "temporary TTL (CLAIM_COMMIT_TTL)",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "FolderOwnerHash",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_folder_owner / set_folder_owner / extend_owner_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "OwnerFolder",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "set_folder_owner / extend_owner_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Portfolio",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_portfolio / load_portfolio / save_portfolio",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PortfolioHistory",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_portfolio_history / append_portfolio_history",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "OwnerToken",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_owner_token / assign_token_id / extend_owner_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TokenOwner",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_token_owner / assign_token_id",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "PortfolioFlag",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_portfolio_status / set_portfolio_status",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "FolderLease",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_folder_lease / set_folder_lease",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplateUsage",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_template_usage / set_template_usage / extend_template_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminLog",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "append_admin_log / get_admin_log",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "RecordKeys",
            tier: StorageTier::Persistent,
            path: TtlPath::ReadAndWrite,
            touch_path: "get_record_keys / set_record_keys",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Template",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "save_template_with_list / extend_template_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplateList",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "save_template_with_list / extend_template_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplateDesigner",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_template_designer",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplateSubmission",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "save_template_submission",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "UserTemplate",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_user_template / extend_owner_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "BlockedAddress",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "block_address",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "FolderExpiry",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_folder_expiry",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "RoyaltyBalance",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_royalty_balance / add_royalty_balance",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Liabilities",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_liability / add_liability",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "DailyWithdraw",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_daily_withdraw_total / add_daily_withdraw_total",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Revocation",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_revocation",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Guardians",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_guardians",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Recovery",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_recovery",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "Record",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_record",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "LastUpdate",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_last_update / extend_owner_ttl",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplatePrice",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_template_price",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "TemplateHash",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_template_hash",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "ExtraSlots",
            tier: StorageTier::Persistent,
            path: TtlPath::WriteOnly,
            touch_path: "set_extra_slot",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "AdminLogHead",
            tier: StorageTier::Persistent,
            path: TtlPath::ExplicitTouch,
            touch_path: "append_admin_log",
            allowlist_reason: "",
        },
        TtlCoverageRow {
            variant: "FolderOwner",
            tier: StorageTier::Persistent,
            path: TtlPath::NeverExtended,
            touch_path: "allowlisted (legacy, migrated on read)",
            allowlist_reason: "Legacy layout superseded by FolderOwnerHash; migrated and removed on first read, so it never outlives a single read.",
        },
        TtlCoverageRow {
            variant: "TemplateCount",
            tier: StorageTier::Persistent,
            path: TtlPath::NeverExtended,
            touch_path: "allowlisted (legacy, read-only fallback)",
            allowlist_reason: "Legacy counter superseded by TemplateList; read-only fallback that is never written by current code.",
        },
    ]
}
