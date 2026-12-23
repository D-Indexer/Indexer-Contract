//! Guardian-based identity recovery.
//!
//! An owner nominates up to `MAX_GUARDIANS` guardians and a threshold. If the
//! owner loses their key, a guardian proposes a `new_owner`. Once `threshold`
//! guardians have approved and the recovery delay has passed, anyone can
//! execute the recovery, which re-keys the Folder, portfolio, template
//! selection and guardian set to `new_owner`. Until then the current owner can
//! cancel, which is the defence against colluding guardians.
//!
//! The recovery delay is a user-facing promise (the owner must have a
//! predictable window to cancel), so per the time ADR it is measured in
//! wall-clock seconds (`Seconds`). Recoveries initiated before the migration
//! only recorded a ledger sequence; those are still honoured by converting
//! their ledger count to seconds with the ledger close time in effect.

use soroban_sdk::{Address, Env, Vec};

use crate::access_control::{require_not_blocked, require_owner};
use crate::constants::{MAX_GUARDIANS, RECOVERY_DELAY_SECONDS};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::time::{Ledgers, Seconds};
use crate::types::{GuardianConfig, Recovery};

pub fn set_guardians(
    env: &Env,
    owner: &Address,
    guardians: &Vec<Address>,
    threshold: u32,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    // Changing guardians mid-recovery would let a key thief swap them out;
    // the owner must cancel first.
    if storage::get_recovery(env, owner).is_some() {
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

/// `new_owner` must be a fresh address: no Folder and no portfolio to clobber.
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
) -> Result<(), ContractError> {
    require_guardian(env, guardian, owner)?;
    require_not_blocked(env, &[guardian, new_owner])?;
    storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    if storage::get_recovery(env, owner).is_some() {
        return Err(ContractError::RecoveryInProgress);
    }
    require_free_target(env, owner, new_owner)?;

    let mut approvals = Vec::new(env);
    approvals.push_back(guardian.clone());
    storage::set_recovery(
        env,
        owner,
        &Recovery {
            new_owner: new_owner.clone(),
            approvals,
            initiated_ledger: Ledgers::now(env).raw(),
            initiated_at: Some(Seconds::now(env)),
        },
    );
    events::recovery_initiated(env, guardian, owner, new_owner);
    Ok(())
}

pub fn approve_recovery(
    env: &Env,
    guardian: &Address,
    owner: &Address,
) -> Result<(), ContractError> {
    require_guardian(env, guardian, owner)?;
    require_not_blocked(env, &[guardian])?;
    let mut recovery = storage::get_recovery(env, owner).ok_or(ContractError::RecoveryNotFound)?;
    if recovery.approvals.contains(guardian) {
        return Err(ContractError::AlreadyApproved);
    }
    recovery.approvals.push_back(guardian.clone());
    storage::set_recovery(env, owner, &recovery);
    events::recovery_approved(env, guardian, owner, recovery.approvals.len());
    Ok(())
}

/// Needs no signature: the owner has lost their key. Safety comes from the
/// guardian threshold and the delay during which the owner can cancel.
pub fn execute_recovery(env: &Env, owner: &Address) -> Result<Address, ContractError> {
    let recovery = storage::get_recovery(env, owner).ok_or(ContractError::RecoveryNotFound)?;
    let config = storage::get_guardians(env, owner).ok_or(ContractError::RecoveryNotFound)?;
    let ready_at = recovery_ready_at(env, &recovery);
    if recovery.approvals.len() < config.threshold || Seconds::now(env) < ready_at {
        return Err(ContractError::RecoveryNotReady);
    }
    let folder_name = storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    // A released lease may have handed the name to someone else.
    if storage::get_folder_owner(env, &folder_name).as_ref() != Some(owner) {
        return Err(ContractError::FolderNotFound);
    }
    // new_owner may have claimed a Folder since the recovery was initiated.
    require_free_target(env, owner, &recovery.new_owner)?;
    // The target may have been blocked after the recovery was initiated.
    require_not_blocked(env, &[&recovery.new_owner])?;

    storage::rekey_identity(env, &folder_name, owner, &recovery.new_owner);
    // Connections are bound to the Folder owner, so they follow the recovery
    // to the new owner (issue #359).
    storage::migrate_connections(env, owner, &recovery.new_owner);
    events::recovery_executed(env, owner, &recovery.new_owner, &folder_name);
    Ok(recovery.new_owner)
}

/// Removes every connection and pending connection request owned by `owner`.
///
/// Called when a Folder is revoked: the graph edges must not outlive the
/// identity that confirmed them (issue #359).
pub fn clear_connections_on_revoke(env: &Env, owner: &Address) {
    storage::remove_connections_for_owner(env, owner);
}
=======

/// Wall-clock instant at which a recovery becomes executable.
///
/// Recoveries created after the migration carry `initiated_at`. Pending
/// recoveries created before it only have `initiated_ledger`; for those we
/// convert the ledger count to seconds using the ledger close time currently
/// in effect, so they still execute after the intended delay.
fn recovery_ready_at(env: &Env, recovery: &Recovery) -> Seconds {
    let initiated_at = match recovery.initiated_at {
        Some(at) => at,
        None => Seconds::from_ledgers(env, Ledgers::new(recovery.initiated_ledger)),
    };
    initiated_at.saturating_add(RECOVERY_DELAY_SECONDS)
}

/// The owner key can veto a recovery, which defends against colluding
/// guardians. A stolen owner key must not be able to veto forever, so once a
/// supermajority of guardians has approved (see the recovery escalation ADR)
/// the recovery is uncancellable by the owner key.
pub fn cancel_recovery(env: &Env, owner: &Address) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    let recovery = storage::get_recovery(env, owner).ok_or(ContractError::RecoveryNotFound)?;
    if let Some(config) = storage::get_guardians(env, owner) {
        if recovery.approvals.len() >= override_threshold(config.threshold, config.guardians.len()) {
            return Err(ContractError::RecoveryUncancellable);
        }
    }
    storage::remove_recovery(env, owner);
    events::recovery_cancelled(env, owner, &recovery.new_owner);
    Ok(())
}

/// Number of guardian approvals that make a recovery immune to an owner-key
/// cancellation: a strict supermajority of the guardian set, and never fewer
/// than the configured threshold.
fn override_threshold(threshold: u32, guardian_count: u32) -> u32 {
    let supermajority = guardian_count / 2 + 1;
    if supermajority > threshold {
        supermajority
    } else {
        threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ConnectionKind;
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::{Env, Symbol};

    fn setup(env: &Env, owner: &Address, guardians: &[Address]) -> Vec<Address> {
        let mut set = Vec::new(env);
        for g in guardians {
            set.push_back(g.clone());
        }
        storage::set_guardians(
            env,
            owner,
            &GuardianConfig {
                guardians: set.clone(),
                threshold: 1,
            },
        );
        set
    }

    #[test]
    fn recovery_migrates_connections_to_new_owner() {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let guardian = Address::generate(&env);
        let peer = Address::generate(&env);
        let new_owner = Address::generate(&env);

        storage::set_owner_folder(&env, &owner, &Symbol::new(&env, "alice"));
        setup(&env, &owner, &[guardian.clone()]);

        let kind = ConnectionKind::WorkedWith;
        storage::put_connection(&env, &owner, &peer, &kind);
        storage::put_pending_connection(&env, &peer, &owner, &kind);

        initiate_recovery(&env, &guardian, &owner, &new_owner).unwrap();
        env.ledger()
            .set_timestamp(env.ledger().timestamp() + RECOVERY_DELAY_SECONDS.raw() + 1);
        execute_recovery(&env, &owner).unwrap();

        assert!(!storage::is_connected(&env, &owner, &peer));
        assert!(storage::is_connected(&env, &new_owner, &peer));
        assert_eq!(storage::connection_count(&env, &owner), 0);
        assert_eq!(storage::connection_count(&env, &new_owner), 1);
        // Pending requests addressed to the old owner follow the recovery too.
        assert!(storage::get_pending_connection(&env, &peer, &new_owner).is_some());
        assert!(storage::get_pending_connection(&env, &peer, &owner).is_none());
    }

    #[test]
    fn revoke_clears_connections_and_pending_requests() {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let peer = Address::generate(&env);

        let kind = ConnectionKind::WorkedWith;
        storage::put_connection(&env, &owner, &peer, &kind);
        storage::put_pending_connection(&env, &owner, &peer, &kind);

        clear_connections_on_revoke(&env, &owner);

        assert!(!storage::is_connected(&env, &owner, &peer));
        assert_eq!(storage::connection_count(&env, &owner), 0);
        assert!(storage::get_pending_connection(&env, &owner, &peer).is_none());
    }
}
