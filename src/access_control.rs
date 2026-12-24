use soroban_sdk::{Address, BytesN, Env, Vec};

use crate::constants::{MAX_ADMINS, MAX_PENDING_ADMIN_CHANGES, RECOVERY_OVERRIDE_THRESHOLD};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::time::{
    Ledgers, Seconds, ADMIN_TIMELOCK, ADMIN_TIMELOCK_LEDGERS, UPGRADE_TIMELOCK_LEDGERS,
};
use crate::types::{AdminChange, AdminOp};

/// Single enforcement point for blocklist semantics (see `docs/SECURITY.md`).
///
/// Returns `ContractError::AddressBlocked` if any of the supplied addresses is
/// currently blocked. Callers pass every address that would take on a role in
/// the operation (actor, target, recipient, ...) so that the policy is applied
/// uniformly across entry points.
pub fn require_not_blocked(env: &Env, addresses: &[&Address]) -> Result<(), ContractError> {
    for address in addresses {
        if storage::is_blocked(env, address) {
            return Err(ContractError::AddressBlocked);
        }
    }
    Ok(())
}

/// Returns `true` when the owner's veto over a recovery is still effective.
///
/// Guardian recovery must survive a compromised owner key: once the number of
/// guardian approvals reaches the supermajority override threshold (the
/// guardian threshold plus `RECOVERY_OVERRIDE_THRESHOLD`, capped at the
/// guardian count), the owner can no longer cancel the recovery.
pub fn owner_cancel_permitted(approvals: u32, threshold: u32, guardian_count: u32) -> bool {
    let override_threshold = threshold
        .saturating_add(RECOVERY_OVERRIDE_THRESHOLD)
        .min(guardian_count);
    approvals < override_threshold
}

pub fn require_admin(env: &Env, caller: &Address) -> Result<(), ContractError> {
    caller.require_auth();
    if !storage::is_admin(env, caller) {
        return Err(ContractError::Unauthorized);
    }
    Ok(())
}

pub fn require_owner(env: &Env, owner: &Address) -> Result<(), ContractError> {
    owner.require_auth();
    // Folder ownership is validated by the caller passing their own address;
    // Soroban's require_auth enforces the signature.
    let _ = env;
    Ok(())
}

/// Internal helper: adds an admin without going through the timelock.
/// Must only be called from `execute_admin_change` (or the bootstrap path).
pub fn add_admin(env: &Env, caller: &Address, new_admin: &Address) -> Result<(), ContractError> {
    require_admin(env, caller)?;
    if storage::is_admin(env, new_admin) {
        return Err(ContractError::AdminAlreadyExists);
    }
    if storage::admin_count(env) >= MAX_ADMINS {
        return Err(ContractError::TooManyAdmins);
    }
    storage::add_admin_entry(env, new_admin);
    events::admin_added(env, caller, new_admin);
    Ok(())
}

/// Internal helper: removes an admin without going through the timelock.
/// Must only be called from `execute_admin_change`.
pub fn remove_admin(env: &Env, caller: &Address, target: &Address) -> Result<(), ContractError> {
    require_admin(env, caller)?;
    if !storage::is_admin(env, target) {
        return Err(ContractError::AdminNotFound);
    }
    if storage::admin_count(env) == 1 {
        return Err(ContractError::CannotRemoveLastAdmin);
    }
    storage::remove_admin_entry(env, target);
    events::admin_removed(env, caller, target);
    Ok(())
}

/// Queues an admin change and returns its op ID. The change becomes
/// executable once `ADMIN_TIMELOCK_LEDGERS` ledgers have elapsed, or
/// `UPGRADE_TIMELOCK_LEDGERS` for `AdminOp::Upgrade`.
///
/// For `AdminOp::Upgrade`, the target wasm must already be uploaded to the
/// network before queueing; the hash is recorded in the `adm_q` event so that
/// monitors and users can fetch and verify the wasm during the timelock.
///
/// Both the ledger-sequence ETA (`eta_ledger`) and the wall-clock ETA
/// (`eta_timestamp`) are stored so that pending changes created before the
/// time-base migration keep working after an upgrade.
pub fn queue_admin_change(
    env: &Env,
    caller: &Address,
    op: AdminOp,
    target: &Address,
) -> Result<u32, ContractError> {
    require_admin(env, caller)?;
    let mut pending = storage::get_pending_admin_changes(env);
    if pending.len() >= MAX_PENDING_ADMIN_CHANGES {
        return Err(ContractError::AdminChangeQueueFull);
    }
    let op_id = storage::next_admin_change_id(env);
    let (delay_ledgers, delay_seconds) = match op {
        AdminOp::Upgrade(_) => (
            UPGRADE_TIMELOCK_LEDGERS,
            UPGRADE_TIMELOCK_LEDGERS.to_seconds_default(),
        ),
        _ => (ADMIN_TIMELOCK_LEDGERS, ADMIN_TIMELOCK),
    };
    let now_ledger = Ledgers::now(env);
    let now_ts = Seconds::now(env);
    let eta_ledger = now_ledger.saturating_add(delay_ledgers).raw();
    let eta_timestamp = now_ts.saturating_add(delay_seconds).raw();
    pending.push_back((
        op_id,
        AdminChange {
            op: op.clone(),
            target: target.clone(),
            eta_ledger,
            eta_timestamp,
        },
    ));
    storage::save_pending_admin_changes(env, &pending);
    match op {
        AdminOp::Upgrade(wasm_hash) => {
            events::admin_change_queued_upgrade(env, caller, op_id, &wasm_hash, eta_ledger);
        }
        _ => {
            events::admin_change_queued(env, caller, op_id, target, eta_ledger);
        }
    }
    Ok(op_id)
}

/// Executes a queued admin change once its ETA has passed. The entry is
/// removed before applying the change, so it can never run twice.
pub fn execute_admin_change(env: &Env, caller: &Address, op_id: u32) -> Result<(), ContractError> {
    require_admin(env, caller)?;
    let pending = storage::get_pending_admin_changes(env);
    let mut found: Option<(u32, AdminChange)> = None;
    let mut remaining: Vec<(u32, AdminChange)> = Vec::new(env);
    for i in 0..pending.len() {
        let entry = pending.get(i).unwrap();
        if entry.0 == op_id {
            found = Some(entry);
        } else {
            remaining.push_back(entry);
        }
    }
    let (_, change) = found.ok_or(ContractError::AdminChangeNotFound)?;
    if !admin_change_ready(env, &change) {
        return Err(ContractError::AdminChangeNotReady);
    }
    storage::save_pending_admin_changes(env, &remaining);
    match change.op {
        AdminOp::Add => apply_add_admin(env, caller, &change.target)?,
        AdminOp::Remove => apply_remove_admin(env, caller, &change.target)?,
        AdminOp::Upgrade(wasm_hash) => apply_upgrade(env, caller, &wasm_hash)?,
    }
    events::admin_change_executed(env, caller, op_id, &change.target);
    Ok(())
}

/// Cancels a queued admin change that has not been executed yet.
pub fn cancel_admin_change(env: &Env, caller: &Address, op_id: u32) -> Result<(), ContractError> {
    require_admin(env, caller)?;
    let pending = storage::get_pending_admin_changes(env);
    let mut found: Option<AdminChange> = None;
    let mut remaining: Vec<(u32, AdminChange)> = Vec::new(env);
    for i in 0..pending.len() {
        let entry = pending.get(i).unwrap();
        if entry.0 == op_id {
            found = Some(entry.1);
        } else {
            remaining.push_back(entry);
        }
    }
    let change = found.ok_or(ContractError::AdminChangeNotFound)?;
    storage::save_pending_admin_changes(env, &remaining);
    events::admin_change_cancelled(env, caller, op_id, &change.target);
    Ok(())
}

/// Returns whether a queued admin change may execute.
///
/// Changes queued after the migration carry both `eta_ledger` and
/// `eta_timestamp`; the wall-clock ETA is authoritative. Changes queued before
/// the migration only have `eta_ledger` set (`eta_timestamp == 0`) and fall
/// back to the ledger-sequence check so they still execute correctly.
fn admin_change_ready(env: &Env, change: &AdminChange) -> bool {
    if change.eta_timestamp != 0 {
        Seconds::now(env).raw() >= change.eta_timestamp
    } else {
        Ledgers::now(env).raw() >= change.eta_ledger
    }
}

fn apply_add_admin(env: &Env, caller: &Address, new_admin: &Address) -> Result<(), ContractError> {
    if storage::is_admin(env, new_admin) {
        return Err(ContractError::AdminAlreadyExists);
    }
    if storage::admin_count(env) >= MAX_ADMINS {
        return Err(ContractError::TooManyAdmins);
    }
    storage::add_admin_entry(env, new_admin);
    events::admin_added(env, caller, new_admin);
    Ok(())
}

fn apply_remove_admin(env: &Env, caller: &Address, target: &Address) -> Result<(), ContractError> {
    if !storage::is_admin(env, target) {
        return Err(ContractError::AdminNotFound);
    }
    if storage::admin_count(env) == 1 {
        return Err(ContractError::CannotRemoveLastAdmin);
    }
    storage::remove_admin_entry(env, target);
    events::admin_removed(env, caller, target);
    Ok(())
}

/// Applies a queued upgrade. The wasm must already be uploaded to the
/// network; `update_current_contract_wasm` traps if the hash is unknown.
fn apply_upgrade(env: &Env, caller: &Address, wasm_hash: &BytesN<32>) -> Result<(), ContractError> {
    let old_version = storage::get_version(env);
    env.deployer()
        .update_current_contract_wasm(wasm_hash.clone());
    storage::set_version(env, old_version + 1);
    events::upgraded(env, caller, old_version, wasm_hash);
    Ok(())
}

/// Lets an admin remove themselves. Refuses when the remaining admin count
/// would drop below `MIN_ADMINS_AFTER_RESIGN`. Emits `adm_rm` with
/// `admin == target == caller`.
pub fn resign_admin(env: &Env, admin: &Address) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let mut admins = storage::get_admins(env);
    let mut found_index: Option<u32> = None;
    for i in 0..admins.len() {
        if admins.get(i) == Some(admin.clone()) {
            found_index = Some(i);
            break;
        }
    }
    match found_index {
        Some(i) => {
            if admins.len() <= crate::constants::MIN_ADMINS_AFTER_RESIGN {
                return Err(ContractError::AdminQuorumTooLow);
            }
            admins.remove(i);
            storage::save_admins(env, &admins);
            events::admin_removed(env, admin, admin);
            Ok(())
        }
        None => Err(ContractError::AdminNotFound),
    }
}

/// Applies or clears the lease configuration. Callers must already have
/// authenticated an admin; this may later be called from the admin timelock
/// where the executor is not necessarily the original admin.
pub fn queue_lease_config(
    env: &Env,
    admin: &Address,
    config: &Option<crate::types::LeaseConfig>,
) -> Result<(), ContractError> {
    match config {
        Some(cfg) => {
            storage::set_lease_config(env, cfg);
            events::lease_config_set(env, admin, cfg.period_secs, cfg.grace_secs);
        }
        None => {
            storage::clear_lease_config(env);
            events::lease_config_set(env, admin, 0, 0);
        }
    }
    Ok(())
}

/// Migrates queued admin changes created under the old ledger-base ETA to
/// wall-clock timestamps. Idempotent.
pub fn migrate_pending_to_seconds(env: &Env) {
    let pending = storage::get_pending_admin_changes(env);
    if pending.is_empty() {
        return;
    }
    let mut migrated: Vec<(u32, AdminChange)> = Vec::new(env);
    for i in 0..pending.len() {
        if let Some((id, mut change)) = pending.get(i) {
            if change.eta_timestamp == 0 {
                change.eta_timestamp = Ledgers::new(change.eta_ledger).to_seconds_default().raw();
                change.eta_ledger = 0;
            }
            migrated.push_back((id, change));
        }
    }
    storage::save_pending_admin_changes(env, &migrated);
}
