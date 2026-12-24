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
    events::recovery_executed(env, owner, &recovery.new_owner, &folder_name);
    Ok(recovery.new_owner)
}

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
        if recovery.approvals.len() >= override_threshold(config.threshold, config.guardians.len())
        {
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
mod mutation_tests {
    use super::*;
    use crate::types::{GuardianConfig, PortfolioNFT, Recovery};
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::{vec, String};

    struct Harness<'a> {
        env: &'a Env,
        contract: Address,
        owner: Address,
        folder: String,
    }

    fn setup(env: &Env) -> Harness<'_> {
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let owner = Address::generate(env);
        let folder = String::from_str(env, "alice.folder");
        env.as_contract(&contract, || {
            storage::set_folder_owner(env, &folder, &owner);
        });
        Harness {
            env,
            contract,
            owner,
            folder,
        }
    }

    impl Harness<'_> {
        fn set_guardians(
            &self,
            guardians: &Vec<Address>,
            threshold: u32,
        ) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                set_guardians(self.env, &self.owner, guardians, threshold)
            })
        }

        fn guardians(&self, guardians: &Vec<Address>, threshold: u32) {
            self.set_guardians(guardians, threshold).unwrap();
        }

        fn initiate(&self, guardian: &Address, new_owner: &Address) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                initiate_recovery(self.env, guardian, &self.owner, new_owner)
            })
        }

        fn approve(&self, guardian: &Address) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                approve_recovery(self.env, guardian, &self.owner)
            })
        }

        fn execute(&self) -> Result<Address, ContractError> {
            self.env
                .as_contract(&self.contract, || execute_recovery(self.env, &self.owner))
        }

        fn cancel(&self) -> Result<(), ContractError> {
            self.env
                .as_contract(&self.contract, || cancel_recovery(self.env, &self.owner))
        }

        fn recovery(&self) -> Option<Recovery> {
            self.env.as_contract(&self.contract, || {
                storage::get_recovery(self.env, &self.owner)
            })
        }

        fn set_folder(&self, folder: &String, owner: &Address) {
            self.env.as_contract(&self.contract, || {
                storage::set_folder_owner(self.env, folder, owner);
            })
        }

        fn block(&self, address: &Address) {
            self.env.as_contract(&self.contract, || {
                storage::block_address(self.env, address);
            });
        }

        fn save_portfolio(&self, owner: &Address) {
            self.env.as_contract(&self.contract, || {
                storage::save_portfolio(
                    self.env,
                    &PortfolioNFT {
                        owner: owner.clone(),
                        template_id: 1,
                        ipfs_cid: String::from_str(self.env, "ipfs://portfolio"),
                        minted_at: 0,
                    },
                );
            });
        }
    }

    fn guardians(env: &Env, count: u32) -> Vec<Address> {
        let mut out = Vec::new(env);
        for _ in 0..count {
            out.push_back(Address::generate(env));
        }
        out
    }

    #[test]
    fn test_mutants_recovery_set_guardians_threshold_zero_is_invalid() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        assert_eq!(
            h.set_guardians(&gs, 0),
            Err(ContractError::InvalidGuardians)
        );
    }

    #[test]
    fn test_mutants_recovery_set_guardians_threshold_above_len_and_equal_len() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        assert_eq!(
            h.set_guardians(&gs, 3),
            Err(ContractError::InvalidGuardians)
        );
        assert_eq!(h.set_guardians(&gs, 2), Ok(()));
    }

    #[test]
    fn test_mutants_recovery_set_guardians_respects_max_boundary() {
        let env = Env::default();
        let h = setup(&env);
        let at_max = guardians(&env, MAX_GUARDIANS);
        assert_eq!(h.set_guardians(&at_max, 1), Ok(()));

        // Threshold equal to the maximum guardian count is still valid.
        assert_eq!(h.set_guardians(&at_max, MAX_GUARDIANS), Ok(()));

        let over_max = guardians(&env, MAX_GUARDIANS + 1);
        assert_eq!(
            h.set_guardians(&over_max, 1),
            Err(ContractError::InvalidGuardians)
        );
    }

    #[test]
    fn test_mutants_recovery_set_guardians_rejects_owner_and_duplicates() {
        let env = Env::default();
        let h = setup(&env);
        let g1 = Address::generate(&env);
        let g2 = Address::generate(&env);

        let with_owner = vec![&env, h.owner.clone(), g1.clone()];
        assert_eq!(
            h.set_guardians(&with_owner, 1),
            Err(ContractError::InvalidGuardians)
        );

        // Adjacent duplicate.
        let adjacent = vec![&env, g1.clone(), g1.clone()];
        assert_eq!(
            h.set_guardians(&adjacent, 1),
            Err(ContractError::InvalidGuardians)
        );

        // Non-adjacent duplicate: the slice check must look past the next
        // entry (kills `slice(i + 1..len)` -> empty/shorter ranges).
        let non_adjacent = vec![&env, g1.clone(), g2.clone(), g1.clone()];
        assert_eq!(
            h.set_guardians(&non_adjacent, 2),
            Err(ContractError::InvalidGuardians)
        );

        // Distinct guardians must be accepted (kills `slice(i..len)` which
        // always finds the element itself).
        let distinct = vec![&env, g1, g2];
        assert_eq!(h.set_guardians(&distinct, 2), Ok(()));
    }

    #[test]
    fn test_mutants_recovery_set_guardians_requires_folder_and_no_active_recovery() {
        let env = Env::default();
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let owner = Address::generate(&env);
        let gs = guardians(&env, 1);
        let missing = env.as_contract(&contract, || set_guardians(&env, &owner, &gs, 1));
        assert_eq!(missing, Err(ContractError::FolderNotFound));

        let h = setup(&env);
        h.guardians(&gs, 1);
        let new_owner = Address::generate(&env);
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        assert_eq!(
            h.set_guardians(&gs, 1),
            Err(ContractError::RecoveryInProgress)
        );
    }

    #[test]
    fn test_mutants_recovery_only_guardians_can_initiate_or_approve() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        h.guardians(&gs, 1);
        let stranger = Address::generate(&env);
        let new_owner = Address::generate(&env);

        assert_eq!(
            h.initiate(&stranger, &new_owner),
            Err(ContractError::NotGuardian)
        );
        assert_eq!(h.initiate(&gs.get(0).unwrap(), &new_owner), Ok(()));
        assert_eq!(h.approve(&stranger), Err(ContractError::NotGuardian));
    }

    #[test]
    fn test_mutants_recovery_guardian_config_missing_is_not_guardian() {
        let env = Env::default();
        let h = setup(&env);
        let g = Address::generate(&env);
        let new_owner = Address::generate(&env);
        assert_eq!(h.initiate(&g, &new_owner), Err(ContractError::NotGuardian));
    }

    #[test]
    fn test_mutants_recovery_initiate_rejects_bad_state_and_blocks() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        h.guardians(&gs, 1);
        let g = gs.get(0).unwrap();
        let new_owner = Address::generate(&env);

        // new_owner must differ from the current owner.
        assert_eq!(
            h.initiate(&g, &h.owner),
            Err(ContractError::FolderAlreadyClaimed)
        );

        // new_owner must not already own a folder.
        let other_owner = Address::generate(&env);
        let other_folder = String::from_str(&env, "bob.folder");
        h.set_folder(&other_folder, &new_owner);
        assert_eq!(
            h.initiate(&g, &new_owner),
            Err(ContractError::FolderAlreadyClaimed)
        );
        h.set_folder(&other_folder, &other_owner);

        // new_owner must not already have a portfolio.
        let with_portfolio = Address::generate(&env);
        h.save_portfolio(&with_portfolio);
        assert_eq!(
            h.initiate(&g, &with_portfolio),
            Err(ContractError::FolderAlreadyClaimed)
        );

        // Blocked guardian or target is rejected.
        let blocked_guardian = gs.get(1).unwrap();
        h.block(&blocked_guardian);
        assert_eq!(
            h.initiate(&blocked_guardian, &new_owner),
            Err(ContractError::AddressBlocked)
        );

        let blocked_target = Address::generate(&env);
        h.block(&blocked_target);
        assert_eq!(
            h.initiate(&g, &blocked_target),
            Err(ContractError::AddressBlocked)
        );
    }

    #[test]
    fn test_mutants_recovery_initiate_requires_owner_folder() {
        let env = Env::default();
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let owner = Address::generate(&env);
        let gs = guardians(&env, 1);
        env.as_contract(&contract, || {
            storage::set_guardians(
                &env,
                &owner,
                &GuardianConfig {
                    guardians: gs.clone(),
                    threshold: 1,
                },
            );
        });
        let new_owner = Address::generate(&env);
        let result = env.as_contract(&contract, || {
            initiate_recovery(&env, &gs.get(0).unwrap(), &owner, &new_owner)
        });
        assert_eq!(result, Err(ContractError::FolderNotFound));
    }

    #[test]
    fn test_mutants_recovery_initiate_records_first_approval_and_rejects_second() {
        let env = Env::default();
        let h = setup(&env);
        env.ledger().set_sequence_number(77);
        env.ledger().set_timestamp(1234);
        let gs = guardians(&env, 2);
        h.guardians(&gs, 2);
        let g = gs.get(0).unwrap();
        let new_owner = Address::generate(&env);
        assert_eq!(h.initiate(&g, &new_owner), Ok(()));

        let rec = h.recovery().unwrap();
        assert_eq!(rec.new_owner, new_owner);
        assert_eq!(rec.approvals.len(), 1);
        assert_eq!(rec.approvals.get(0), Some(g.clone()));
        assert_eq!(rec.initiated_ledger, 77);
        assert_eq!(rec.initiated_at, Some(Seconds(1234)));

        assert_eq!(
            h.initiate(&g, &new_owner),
            Err(ContractError::RecoveryInProgress)
        );
    }

    #[test]
    fn test_mutants_recovery_approve_rejects_duplicate_and_blocked() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 3);
        h.guardians(&gs, 2);
        let new_owner = Address::generate(&env);
        assert_eq!(
            h.approve(&gs.get(0).unwrap()),
            Err(ContractError::RecoveryNotFound)
        );
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        assert_eq!(
            h.approve(&gs.get(0).unwrap()),
            Err(ContractError::AlreadyApproved)
        );

        let blocked = gs.get(1).unwrap();
        h.block(&blocked);
        assert_eq!(h.approve(&blocked), Err(ContractError::AddressBlocked));

        assert_eq!(h.approve(&gs.get(2).unwrap()), Ok(()));
        let rec = h.recovery().unwrap();
        assert_eq!(rec.approvals.len(), 2);
        // The new approval must be appended, not replace the initiator.
        assert_eq!(rec.approvals.get(0), Some(gs.get(0).unwrap()));
        assert_eq!(rec.approvals.get(1), Some(gs.get(2).unwrap()));
    }

    #[test]
    fn test_mutants_recovery_execute_requires_threshold_and_exact_ready_time() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 3);
        h.guardians(&gs, 2);
        let new_owner = Address::generate(&env);
        env.ledger().set_timestamp(1_000);
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();

        let ready = 1_000u64 + RECOVERY_DELAY_SECONDS.0;

        // One approval is below the threshold, even after the delay.
        env.ledger().set_timestamp(ready);
        assert_eq!(h.execute(), Err(ContractError::RecoveryNotReady));

        // Two approvals are enough, but not one second early.
        h.approve(&gs.get(1).unwrap()).unwrap();
        env.ledger().set_timestamp(ready - 1);
        assert_eq!(h.execute(), Err(ContractError::RecoveryNotReady));

        // Exactly at ready_at is allowed (kills `<` -> `<=`).
        env.ledger().set_timestamp(ready);
        assert_eq!(h.execute(), Ok(new_owner.clone()));
        assert_eq!(
            env.as_contract(&h.contract, || storage::get_folder_owner(&env, &h.folder)),
            Some(new_owner.clone())
        );
        assert_eq!(
            env.as_contract(&h.contract, || storage::get_owner_folder(&env, &new_owner)),
            Some(h.folder.clone())
        );
    }

    #[test]
    fn test_mutants_recovery_execute_missing_recovery_or_guardians() {
        let env = Env::default();
        let h = setup(&env);
        assert_eq!(h.execute(), Err(ContractError::RecoveryNotFound));
        assert_eq!(h.cancel(), Err(ContractError::RecoveryNotFound));

        let gs = guardians(&env, 2);
        h.guardians(&gs, 1);
        let new_owner = Address::generate(&env);
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        env.as_contract(&h.contract, || {
            storage::remove_guardians(&env, &h.owner);
        });
        assert_eq!(h.execute(), Err(ContractError::RecoveryNotFound));
    }

    #[test]
    fn test_mutants_recovery_execute_rechecks_folder_target_and_blocklist() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        h.guardians(&gs, 1);
        let g = gs.get(0).unwrap();
        let new_owner = Address::generate(&env);
        env.ledger().set_timestamp(10_000);
        let ready = 10_000u64 + RECOVERY_DELAY_SECONDS.0;

        // Folder transferred to someone else while recovery is pending.
        h.initiate(&g, &new_owner).unwrap();
        let usurper = Address::generate(&env);
        h.set_folder(&h.folder, &usurper);
        env.ledger().set_timestamp(ready);
        assert_eq!(h.execute(), Err(ContractError::FolderNotFound));
        h.set_folder(&h.folder, &h.owner);
        h.cancel().unwrap();

        // new_owner claimed a folder after the recovery was initiated.
        h.initiate(&g, &new_owner).unwrap();
        let claimed = String::from_str(&env, "claimed.folder");
        h.set_folder(&claimed, &new_owner);
        assert_eq!(h.execute(), Err(ContractError::FolderAlreadyClaimed));
        env.as_contract(&h.contract, || {
            storage::set_folder_owner(&env, &claimed, &usurper);
        });
        h.cancel().unwrap();

        // new_owner was blocked after the recovery was initiated.
        h.initiate(&g, &new_owner).unwrap();
        h.block(&new_owner);
        assert_eq!(h.execute(), Err(ContractError::AddressBlocked));
    }

    #[test]
    fn test_mutants_recovery_cancel_escalation_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 4);
        h.guardians(&gs, 2);
        let new_owner = Address::generate(&env);

        // 4 guardians, threshold 2 => override threshold is 3.
        assert_eq!(override_threshold(2, 4), 3);
        assert_eq!(override_threshold(2, 3), 2);
        assert_eq!(override_threshold(4, 5), 4);

        // Two approvals: still cancellable by the owner.
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        h.approve(&gs.get(1).unwrap()).unwrap();
        assert_eq!(h.recovery().unwrap().approvals.len(), 2);
        assert_eq!(h.cancel(), Ok(()));
        assert!(h.recovery().is_none());

        // Three approvals: supermajority, owner can no longer cancel.
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        h.approve(&gs.get(1).unwrap()).unwrap();
        h.approve(&gs.get(2).unwrap()).unwrap();
        assert_eq!(h.recovery().unwrap().approvals.len(), 3);
        assert_eq!(h.cancel(), Err(ContractError::RecoveryUncancellable));
    }

    #[test]
    fn test_mutants_recovery_cancel_without_guardian_config_is_allowed() {
        let env = Env::default();
        let h = setup(&env);
        let gs = guardians(&env, 2);
        h.guardians(&gs, 1);
        let new_owner = Address::generate(&env);
        h.initiate(&gs.get(0).unwrap(), &new_owner).unwrap();
        env.as_contract(&h.contract, || {
            storage::remove_guardians(&env, &h.owner);
        });
        assert_eq!(h.cancel(), Ok(()));
        assert!(h.recovery().is_none());
    }

    #[test]
    fn test_mutants_recovery_ready_at_uses_delay_and_saturates() {
        let env = Env::default();
        let base = Recovery {
            new_owner: Address::generate(&env),
            approvals: Vec::new(&env),
            initiated_ledger: 10,
            initiated_at: Some(Seconds(100)),
        };
        assert_eq!(
            recovery_ready_at(&env, &base),
            Seconds(100).saturating_add(RECOVERY_DELAY_SECONDS)
        );

        let saturated = Recovery {
            initiated_at: Some(Seconds(u64::MAX)),
            ..base.clone()
        };
        assert_eq!(recovery_ready_at(&env, &saturated), Seconds(u64::MAX));

        let zero_ledger = Recovery {
            initiated_ledger: 0,
            initiated_at: None,
            ..base.clone()
        };
        assert_eq!(
            recovery_ready_at(&env, &zero_ledger),
            RECOVERY_DELAY_SECONDS
        );

        // A legacy ledger-based recovery still includes its converted delay.
        let legacy = Recovery {
            initiated_ledger: 100,
            initiated_at: None,
            ..base
        };
        assert!(recovery_ready_at(&env, &legacy) > RECOVERY_DELAY_SECONDS);
    }
}
