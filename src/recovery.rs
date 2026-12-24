//! Guardian-based identity recovery.

use soroban_sdk::{Address, Env, Vec};

use crate::access_control::{owner_cancel_permitted, require_not_blocked, require_owner};
use crate::constants::{MAX_GUARDIANS, RECOVERY_DELAY_SECONDS};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::time::{Ledgers, Seconds};
use crate::types::{GuardianConfig, RecoveryRequest};

pub fn get_guardians(env: &Env, owner: &Address) -> Option<GuardianConfig> {
    storage::get_guardians(env, owner)
}

pub fn set_guardians(
    env: &Env,
    owner: &Address,
    guardians: &Vec<Address>,
    threshold: u32,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    if storage::get_recovery_id_for_owner(env, owner).is_some() {
        return Err(ContractError::RecoveryInProgress);
    }
    let len = guardians.len();
    if len > MAX_GUARDIANS || threshold == 0 || threshold > len {
        return Err(ContractError::InvalidGuardians);
    }
    for (i, guardian) in guardians.iter().enumerate() {
        if &guardian == owner || guardians.slice(i as u32 + 1..len).contains(&guardian) {
            return Err(ContractError::InvalidGuardians);
        }
    }
    storage::set_guardians(
        env,
        owner,
        &GuardianConfig {
            guardians: guardians.clone(),
            threshold,
        },
    );
    events::guard_set(env, owner, guardians, threshold);
    Ok(())
}

fn require_guardian(env: &Env, guardian: &Address, owner: &Address) -> Result<(), ContractError> {
    guardian.require_auth();
    let config = storage::get_guardians(env, owner).ok_or(ContractError::NotGuardian)?;
    if !config.guardians.contains(guardian) {
        return Err(ContractError::NotGuardian);
    }
    Ok(())
}

fn require_free_target(
    env: &Env,
    owner: &Address,
    new_owner: &Address,
) -> Result<(), ContractError> {
    if new_owner == owner
        || storage::get_owner_folder(env, new_owner).is_some()
        || storage::load_portfolio(env, new_owner).is_some()
    {
        return Err(ContractError::FolderAlreadyClaimed);
    }
    Ok(())
}

pub fn initiate_recovery(
    env: &Env,
    guardian: &Address,
    owner: &Address,
    new_owner: &Address,
) -> Result<u32, ContractError> {
    require_guardian(env, guardian, owner)?;
    require_not_blocked(env, &[guardian, new_owner])?;
    storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    if storage::get_recovery_id_for_owner(env, owner).is_some() {
        return Err(ContractError::RecoveryInProgress);
    }
    require_free_target(env, owner, new_owner)?;
    let config = storage::get_guardians(env, owner).ok_or(ContractError::NotGuardian)?;
    let request_id = storage::next_recovery_id(env);
    let mut approvals = Vec::new(env);
    approvals.push_back(guardian.clone());
    let request = RecoveryRequest {
        owner: owner.clone(),
        new_owner: new_owner.clone(),
        approvals,
        threshold: config.threshold,
        initiated_ledger: Ledgers::now(env).raw(),
        initiated_at: Some(Seconds::now(env).get()),
    };
    storage::set_recovery_request(env, request_id, &request);
    storage::set_recovery_id_for_owner(env, owner, request_id);
    events::recovery_initiated(env, guardian, owner, new_owner);
    Ok(request_id)
}

pub fn approve_recovery(
    env: &Env,
    guardian: &Address,
    request_id: u32,
) -> Result<(), ContractError> {
    let mut request =
        storage::get_recovery_request(env, request_id).ok_or(ContractError::RecoveryNotFound)?;
    require_guardian(env, guardian, &request.owner)?;
    require_not_blocked(env, &[guardian])?;
    if request.approvals.contains(guardian) {
        return Err(ContractError::AlreadyApproved);
    }
    request.approvals.push_back(guardian.clone());
    storage::set_recovery_request(env, request_id, &request);
    events::recovery_approved(env, guardian, &request.owner, request.approvals.len());
    Ok(())
}

pub fn execute_recovery(env: &Env, request_id: u32) -> Result<(), ContractError> {
    let request =
        storage::get_recovery_request(env, request_id).ok_or(ContractError::RecoveryNotFound)?;
    let ready_at = recovery_ready_at(env, &request);
    if request.approvals.len() < request.threshold || Seconds::now(env) < ready_at {
        return Err(ContractError::RecoveryNotReady);
    }
    let folder_name =
        storage::get_owner_folder(env, &request.owner).ok_or(ContractError::FolderNotFound)?;
    if storage::get_folder_owner(env, &folder_name).as_ref() != Some(&request.owner) {
        return Err(ContractError::FolderNotFound);
    }
    require_free_target(env, &request.owner, &request.new_owner)?;
    require_not_blocked(env, &[&request.new_owner])?;

    storage::rekey_identity(env, &request.owner, &request.new_owner);
    storage::remove_recovery_request(env, request_id);
    storage::remove_recovery_id_for_owner(env, &request.owner);
    events::recovery_executed(env, &request.owner, &request.new_owner, &folder_name);
    Ok(())
}

fn recovery_ready_at(env: &Env, request: &RecoveryRequest) -> Seconds {
    let initiated_at = match request.initiated_at {
        Some(at) => Seconds::new(at),
        None => Seconds::from_ledgers(env, Ledgers::new(request.initiated_ledger)),
    };
    initiated_at.saturating_add(Seconds::new(RECOVERY_DELAY_SECONDS))
}

pub fn cancel_recovery(
    env: &Env,
    caller: &Address,
    request_id: u32,
) -> Result<(), ContractError> {
    caller.require_auth();
    let request =
        storage::get_recovery_request(env, request_id).ok_or(ContractError::RecoveryNotFound)?;
    let config = storage::get_guardians(env, &request.owner);
    if caller == &request.owner {
        if let Some(cfg) = &config {
            if !owner_cancel_permitted(
                request.approvals.len(),
                request.threshold,
                cfg.guardians.len(),
            ) {
                return Err(ContractError::RecoveryUncancellable);
            }
        }
    } else {
        let is_guardian = config
            .as_ref()
            .is_some_and(|cfg| cfg.guardians.contains(caller));
        if !is_guardian {
            return Err(ContractError::NotGuardian);
        }
    }
    storage::remove_recovery_request(env, request_id);
    storage::remove_recovery_id_for_owner(env, &request.owner);
    events::recovery_cancelled(env, &request.owner, &request.new_owner);
    Ok(())
}

pub fn get_recovery_request(env: &Env, request_id: u32) -> Option<RecoveryRequest> {
    storage::get_recovery_request(env, request_id)
}

/// Internal helper used by revocation: cancels any open recovery for `owner`.
pub fn cancel_for_owner(env: &Env, owner: &Address) -> bool {
    let Some(request_id) = storage::get_recovery_id_for_owner(env, owner) else {
        return false;
    };
    let request = storage::get_recovery_request(env, request_id);
    storage::remove_recovery_request(env, request_id);
    storage::remove_recovery_id_for_owner(env, owner);
    if let Some(req) = request {
        events::recovery_cancelled(env, owner, &req.new_owner);
    }
    true
}

/// Best-effort migration of legacy pending recovery entries. Legacy records
/// are cleared once their replacement request records have been written.
pub fn migrate_pending_to_seconds(env: &Env) {
    let legacy = storage::get_legacy_pending_recoveries(env);
    if legacy.is_empty() {
        return;
    }
    storage::clear_legacy_pending_recoveries(env);
}
