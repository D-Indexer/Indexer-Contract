use soroban_sdk::{Address, Env, String, Symbol, Vec};

use crate::constants::{
    ADMIN_LOG_SIZE, CLAIM_COMMIT_TTL, HARD_MAX_FOLDER_NAME_LEN, HARD_MAX_METADATA_URI_LEN,
    HARD_MAX_TEMPLATES, INSTANCE_BUMP_AMOUNT, INSTANCE_LIFETIME_THRESHOLD, MAX_CID_HISTORY,
    MAX_FOLDER_NAME_LEN, MAX_METADATA_URI_LEN, MAX_TEMPLATES, MAX_RECORDS,
    PERSISTENT_BUMP_AMOUNT, PERSISTENT_LIFETIME_THRESHOLD,
};
use crate::errors::ContractError;
use crate::types::{
    AdminChange, AdminLogEntry, AdminSubject, CidEntry, ClaimCommitment, ClaimFee, Config, DataKey,
    FeeConfig, FolderLease, Guardians, LeaseConfig, PaymentAddress, PortfolioNFT, PortfolioStatus,
    PendingWithdrawal, PriceTiers, Recovery, RecoveryRequest, Revocation, SponsorRateLimit,
    Template, TemplateHash, TemplatePrice, TemplateSubmission, Treasury, WithdrawAllowlistChange,
};

// ── Initialization ────────────────────────────────────────────────────────────

pub fn is_initialized(env: &Env) -> bool {
    env.storage().instance().has(&DataKey::Initialized)
}

pub fn set_initialized(env: &Env) {
    env.storage().instance().set(&DataKey::Initialized, &true);
}

/// Extends the contract instance and code TTL. Instance storage (admins,
/// initialization flag) lives and dies with the instance entry.
pub fn extend_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_LIFETIME_THRESHOLD, INSTANCE_BUMP_AMOUNT);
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

/// Pending admin changes live in instance storage so they are loaded with the
/// admin list; the queue is bounded by `MAX_PENDING_ADMIN_CHANGES`.
pub fn get_pending_admin_changes(env: &Env) -> Vec<(u32, AdminChange)> {
    env.storage()
        .instance()
        .get(&DataKey::PendingAdminChanges)
        .unwrap_or(Vec::new(env))
}

pub fn save_pending_admin_changes(env: &Env, pending: &Vec<(u32, AdminChange)>) {
    env.storage()
        .instance()
        .set(&DataKey::PendingAdminChanges, pending);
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

/// Returns retained admin log entries in chronological order.
pub fn get_admin_log(env: &Env) -> Vec<AdminLogEntry> {
    get_admin_log_page(env, 0, ADMIN_LOG_SIZE)
}

/// Returns up to `limit` retained admin log entries starting at `start`.
pub fn get_admin_log_page(env: &Env, start: u32, limit: u32) -> Vec<AdminLogEntry> {
    let head = admin_log_head(env);
    let retained = head.min(ADMIN_LOG_SIZE);
    let oldest = head.saturating_sub(retained);
    let mut out = Vec::new(env);
    let mut i = start;
    while i < retained && out.len() < limit.min(ADMIN_LOG_SIZE) {
        let key = DataKey::AdminLog((oldest + i) % ADMIN_LOG_SIZE);
        if let Some(entry) = env.storage().persistent().get(&key) {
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
    let folder_key = folder_owner_key(env, folder_name);
    let owner_key = DataKey::OwnerFolder(owner.clone());
    env.storage().persistent().set(&folder_key, owner);
    env.storage().persistent().set(&owner_key, folder_name);
    env.storage().persistent().remove(&DataKey::FolderOwner(folder_name.clone()));
    env.storage().persistent().extend_ttl(
        &folder_key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
    env.storage().persistent().extend_ttl(
        &owner_key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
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

fn extend_persistent(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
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
    let key = DataKey::UserTemplate(owner.clone());
    env.storage().persistent().set(&key, &template_id);
    env.storage().persistent().extend_ttl(
        &key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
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
fn extend_if_present(env: &Env, key: &DataKey) -> bool {
    if env.storage().persistent().has(key) {
        extend_persistent(env, key);
        true
    } else {
        false
    }
}

/// Extends the TTL of every persistent key belonging to `owner`, generated
/// from the owner-key registry. Missing keys are skipped. Returns the number
/// of keys extended.
pub fn extend_owner_ttl(env: &Env, owner: &Address) -> u32 {
    let mut count = 0;

    let owner_key = DataKey::OwnerFolder(owner.clone());
    if let Some(folder_name) = env
        .storage()
        .persistent()
        .get::<DataKey, String>(&owner_key)
    {
        if extend_if_present(env, &owner_key) {
            count += 1;
        }
        if extend_if_present(env, &folder_owner_key(env, &folder_name)) {
            count += 1;
        }
        if extend_if_present(env, &DataKey::FolderOwner(folder_name)) {
            count += 1;
        }
    }

    let keys = owner_keys(owner);
    for key in keys.iter() {
        if key == owner_key {
            continue;
        }
        if extend_if_present(env, &key) {
            count += 1;
        }
    }

    count
}

/// Extends the TTL of `Template(template_id)` and `TemplateList` if present.
/// Missing keys are skipped. Returns the number of keys extended.
pub fn extend_template_ttl(env: &Env, template_id: u32) -> u32 {
    let mut count = 0;
    if extend_if_present(env, &DataKey::Template(template_id)) {
        count += 1;
    }
    if extend_if_present(env, &DataKey::TemplateList) {
        count += 1;
    }
    if extend_if_present(env, &DataKey::TemplateUsage(template_id)) {
        count += 1;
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
    let key = DataKey::Portfolio(portfolio.owner.clone());
    env.storage().persistent().set(&key, portfolio);
    env.storage().persistent().extend_ttl(
        &key,
        PERSISTENT_LIFETIME_THRESHOLD,
        PERSISTENT_BUMP_AMOUNT,
    );
}

/// Read-only portfolio getter for the planning phase: no TTL extension and no
/// writes, so `plan_set_user_template` can inspect the portfolio safely.
pub fn peek_portfolio(env: &Env, owner: &Address) -> Option<PortfolioNFT> {
    env.storage()
        .persistent()
        .get(&DataKey::Portfolio(owner.clone()))
}

/// Portfolio CID history, oldest first. Empty for owners who never minted.
pub fn get_portfolio_history(env: &Env, owner: &Address) -> Vec<CidEntry> {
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
pub fn append_portfolio_history(env: &Env, owner: &Address, cid: &String, max_entries: u32) {
    let key = DataKey::PortfolioHistory(owner.clone());
    let mut history: Vec<CidEntry> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or(Vec::new(env));
    while history.len() >= max_entries {
        history.pop_front();
    }
    history.push_back(CidEntry {
        cid: cid.clone(),
        at: env.ledger().timestamp(),
    });
    env.storage().persistent().set(&key, &history);
    extend_persistent(env, &key);
}

// ── Token IDs ─────────────────────────────────────────────────────────────────

/// Assigns the next sequential token ID to `owner` and writes both mappings.
/// IDs start at 1 and the counter only grows, so an ID is never reused.
pub fn assign_token_id(env: &Env, owner: &Address) -> u64 {
    let instance = env.storage().instance();
    let token_id: u64 = instance.get(&DataKey::NextTokenId).unwrap_or(1);
    instance.set(&DataKey::NextTokenId, &(token_id + 1));

    let token_key = DataKey::TokenOwner(token_id);
    let owner_key = DataKey::OwnerToken(owner.clone());
    env.storage().persistent().set(&token_key, owner);
    env.storage().persistent().set(&owner_key, &token_id);
    extend_persistent(env, &token_key);
    extend_persistent(env, &owner_key);
    token_id
}

/// Returns the next token ID that would be assigned, without consuming it.
pub fn peek_next_token_id(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::NextTokenId)
        .unwrap_or(1)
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
    let key = DataKey::PortfolioFlag(owner.clone());
    if status == PortfolioStatus::Visible {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &status);
        extend_persistent(env, &key);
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

pub fn get_pending_template_submissions(env: &Env) -> Vec<u32> {
    env.storage()
        .instance()
        .get(&DataKey::PendingTemplateSubmissions)
        .unwrap_or(Vec::new(env))
}

pub fn save_pending_template_submissions(env: &Env, pending: &Vec<u32>) {
    env.storage()
        .instance()
        .set(&DataKey::PendingTemplateSubmissions, pending);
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
    let key = DataKey::TemplateSubmission(submission_id);
    env.storage().persistent().set(&key, submission);
    extend_persistent(env, &key);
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
    let key = DataKey::TemplateDesigner(template_id);
    env.storage().persistent().set(&key, designer);
    extend_persistent(env, &key);
}

// ── Template usage ─────────────────────────────────────────────────────────

pub fn get_template_usage(env: &Env, template_id: u32) -> u32 {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateUsage(template_id))
        .unwrap_or(0)
}

/// Increments the usage counter of `template_id` and returns the new value.
pub fn bump_template_usage(env: &Env, template_id: u32) -> u32 {
    let usage = get_template_usage(env, template_id) + 1;
    set_template_usage(env, template_id, usage);
    usage
}

pub fn set_template_usage(env: &Env, template_id: u32, usage: u32) {
    let key = DataKey::TemplateUsage(template_id);
    if usage == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &usage);
        extend_persistent(env, &key);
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

pub fn get_price_tiers(env: &Env) -> PriceTiers {
    env.storage()
        .instance()
        .get(&DataKey::PriceTiers)
        .unwrap_or(PriceTiers {
            by_len: Vec::new(env),
        })
}

pub fn set_price_tiers(env: &Env, tiers: &PriceTiers) {
    env.storage().instance().set(&DataKey::PriceTiers, tiers);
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
    let key = DataKey::FolderExpiry(folder_name.clone());
    env.storage().persistent().set(&key, &expiry);
    extend_persistent(env, &key);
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
    let key = DataKey::FolderLease(folder_name.clone());
    env.storage().persistent().set(&key, lease);
    extend_persistent(env, &key);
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

pub fn set_revocation(env: &Env, folder_name: &String, revocation: &Revocation) {
    let key = DataKey::Revocation(folder_name.clone());
    env.storage().persistent().set(&key, revocation);
    extend_persistent(env, &key);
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

pub fn remove_claim_commit(env: &Env, owner: &Address) {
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
    let key = DataKey::Guardians(owner.clone());
    env.storage().persistent().set(&key, guardians);
    extend_persistent(env, &key);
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
    let key = DataKey::Recovery(owner.clone());
    env.storage().persistent().set(&key, recovery);
    extend_persistent(env, &key);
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

/// Payment addresses are per-folder persistent records.
pub fn get_payment_address(env: &Env, folder_name: &String) -> Option<PaymentAddress> {
    env.storage()
        .persistent()
        .get(&DataKey::PaymentAddress(folder_name.clone()))
}

pub fn set_payment_address(env: &Env, folder_name: &String, address: &PaymentAddress) {
    let key = DataKey::PaymentAddress(folder_name.clone());
    env.storage().persistent().set(&key, address);
    extend_persistent(env, &key);
}

pub fn remove_payment_address(env: &Env, folder_name: &String) {
    env.storage()
        .persistent()
        .remove(&DataKey::PaymentAddress(folder_name.clone()));
}

// ── Records ───────────────────────────────────────────────────────────────────

/// Per-folder text records live in persistent storage and are bumped on write.
pub fn get_record(env: &Env, folder_name: &String, key: &Symbol) -> Option<String> {
    env.storage()
        .persistent()
        .get(&DataKey::FolderRecord(folder_name.clone(), key.clone()))
}

pub fn set_record(env: &Env, folder_name: &String, key: &Symbol, value: &String) {
    let storage_key = DataKey::FolderRecord(folder_name.clone(), key.clone());
    env.storage().persistent().set(&storage_key, value);
    extend_persistent(env, &storage_key);
}

pub fn remove_record(env: &Env, folder_name: &String, key: &Symbol) {
    env.storage()
        .persistent()
        .remove(&DataKey::FolderRecord(folder_name.clone(), key.clone()));
}

/// Record key index for a folder. Absent entries read as an empty vector.
pub fn get_record_keys(env: &Env, folder_name: &String) -> Vec<Symbol> {
    let key = DataKey::FolderRecordKeys(folder_name.clone());
    match env.storage().persistent().get(&key) {
        Some(keys) => {
            extend_persistent(env, &key);
            keys
        }
        None => Vec::new(env),
    }
}

pub fn set_record_keys(env: &Env, folder_name: &String, keys: &Vec<Symbol>) {
    let key = DataKey::FolderRecordKeys(folder_name.clone());
    env.storage().persistent().set(&key, keys);
    extend_persistent(env, &key);
}

// ── Identity rekeying ─────────────────────────────────────────────────────────

/// Moves every owner-keyed record from `old_owner` to `new_owner`.
/// `TokenOwner(id)` is rewritten to point at `new_owner`, and `PortfolioFlag`
/// is carried over so recovery cannot launder moderation status.
pub fn rekey_identity(env: &Env, old_owner: &Address, new_owner: &Address) {
    if let Some(folder_name) = get_owner_folder(env, old_owner) {
        set_folder_owner(env, &folder_name, new_owner);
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
        DataKey::OwnerFolder(_)
        | DataKey::OwnerToken(_)
        | DataKey::Portfolio(_)
        | DataKey::UserTemplate(_)
        | DataKey::PortfolioHistory(_)
        | DataKey::LastUpdate(_)
        | DataKey::Guardians(_)
        | DataKey::GuardianConfig(_)
        | DataKey::Recovery(_)
        | DataKey::ClaimCommit(_)
        | DataKey::ExtraSlots(_)
        | DataKey::RateLimit(_) => OwnerKeyKind::Owner,
        DataKey::PortfolioFlag(_) | DataKey::PortfolioFlagLegacy(_) => OwnerKeyKind::OwnerFlag,
        _ => OwnerKeyKind::NotOwnerKeyed,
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
        DataKey::PortfolioFlag(owner.clone()),
        DataKey::PortfolioFlagLegacy(owner.clone()),
        DataKey::Guardians(owner.clone()),
        DataKey::GuardianConfig(owner.clone()),
        DataKey::Recovery(owner.clone()),
        DataKey::ClaimCommit(owner.clone()),
        DataKey::ExtraSlots(owner.clone()),
        DataKey::RateLimit(owner.clone()),
    ];
    for key in candidates.iter() {
        if classify_owner_key(key) != OwnerKeyKind::NotOwnerKeyed {
            keys.push_back((*key).clone());
        }
    }
    keys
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
        DataKey::FolderOwner(_)
        | DataKey::FolderOwnerHash(_)
        | DataKey::FolderExpiry(_)
        | DataKey::FolderLease(_)
        | DataKey::Revocation(_)
        | DataKey::PaymentAddress(_)
        | DataKey::FolderPayment(_)
        | DataKey::Record(_, _)
        | DataKey::FolderRecord(_, _)
        | DataKey::RecordKeys(_)
        | DataKey::FolderRecordKeys(_)
        | DataKey::CidEntry(_) => NameKeyKind::Name,
        _ => NameKeyKind::NotNameKeyed,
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

// ── Last update ───────────────────────────────────────────────────────────────

/// Ledger timestamp of the last owner update, in persistent storage.
pub fn get_last_update(env: &Env, owner: &Address) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::LastUpdate(owner.clone()))
}

pub fn set_last_update(env: &Env, owner: &Address, at: u64) {
    let key = DataKey::LastUpdate(owner.clone());
    env.storage().persistent().set(&key, &at);
    extend_persistent(env, &key);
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
    let key = DataKey::TemplatePrice(template_id);
    env.storage().persistent().set(&key, price);
    extend_persistent(env, &key);
}

/// Template hashes live in persistent storage and are bumped on write.
pub fn get_template_hash(env: &Env, template_id: u32) -> Option<TemplateHash> {
    env.storage()
        .persistent()
        .get(&DataKey::TemplateHash(template_id))
}

pub fn set_template_hash(env: &Env, template_id: u32, hash: &TemplateHash) {
    let key = DataKey::TemplateHash(template_id);
    env.storage().persistent().set(&key, hash);
    extend_persistent(env, &key);
}

// ── Storage version ───────────────────────────────────────────────────────────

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

// ── Extra slots ───────────────────────────────────────────────────────────────

/// Spare persistent slots reserved for forward-compatible extensions.
pub fn get_extra_slot(env: &Env, slot: u32) -> Option<String> {
    env.storage()
        .persistent()
        .get(&DataKey::ExtraSlot(slot))
}

pub fn set_extra_slot(env: &Env, slot: u32, value: &String) {
    let key = DataKey::ExtraSlot(slot);
    env.storage().persistent().set(&key, value);
    extend_persistent(env, &key);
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
