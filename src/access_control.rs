use soroban_sdk::{Address, BytesN, Env, Vec};

use crate::constants::{MAX_ADMINS, MAX_PENDING_ADMIN_CHANGES, RECOVERY_OVERRIDE_THRESHOLD};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::time::{
    Ledgers, Seconds, ADMIN_TIMELOCK, ADMIN_TIMELOCK_LEDGERS, UPGRADE_TIMELOCK_LEDGERS,
};
use crate::types::{AdminChange, AdminOp};

/// Per-feature circuit breaker flags (issue #360).
///
/// Each bit identifies a feature that operators can pause independently so a
/// bug in one area (e.g. royalty transfers) does not require a global stop.
/// Breakers are stored as a bitmask in instance storage.
///
/// Pausing is immediate for any admin; unpausing is queued through the admin
/// timelock (see `set_paused`).
///
/// Exit paths are **never** pausable and must not consult the breaker:
/// reads, `cancel_recovery`, `claim_royalties`, and `extend_*_ttl`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Feature {
    /// Portfolio minting (`mint_portfolio`).
    Mints = 1 << 0,
    /// Template switching / template updates.
    Updates = 1 << 1,
    /// Economics: royalty transfers, fee configuration, payouts.
    Economics = 1 << 2,
    /// Claims (non-exit claim flows; `claim_royalties` is never pausable).
    Claims = 1 << 3,
}

impl Feature {
    /// Returns the bitflag for this feature.
    pub const fn bit(self) -> u32 {
        self as u32
    }

    /// Returns the bitflag for this feature (alias for `bit`).
    pub const fn mask(self) -> u32 {
        self as u32
    }
}

/// Bitmask of every pausable feature.
pub const ALL_FEATURES: u32 =
    Feature::Mints.bit() | Feature::Updates.bit() | Feature::Economics.bit() | Feature::Claims.bit();

/// Returns `true` when `feature` is currently paused.
pub fn is_feature_paused(env: &Env, feature: Feature) -> bool {
    (storage::get_paused_features(env) & feature.bit()) != 0
}

/// Returns `true` when any of the supplied feature bits are paused.
pub fn is_any_feature_paused(env: &Env, features: u32) -> bool {
    (storage::get_paused_features(env) & features) != 0
}

/// Enforcement helper for pausable entry points.
///
/// Returns `ContractError::FeaturePaused(feature)` when the feature's breaker
/// is open. Never call this from a never-pausable exit path (reads,
/// `cancel_recovery`, `claim_royalties`, `extend_*_ttl`).
pub fn require_feature_enabled(env: &Env, feature: Feature) -> Result<(), ContractError> {
    if is_feature_paused(env, feature) {
        return Err(ContractError::FeaturePaused(feature as u32));
    }
    Ok(())
}

/// Sets or clears the breaker bits in `features`.
///
/// Asymmetric safety design:
/// - **Pausing** (`paused == true`) is immediate and may be performed by any
///   admin, so operators can react to an incident without waiting.
/// - **Unpausing** (`paused == false`) is queued through the admin timelock
///   (`AdminOp::UnpauseFeatures`) and only takes effect once the timelock has
///   elapsed and the change is executed.
///
/// Returns the queued op ID when an unpause was queued, or `None` when the
/// pause took effect immediately.
pub fn set_paused(
    env: &Env,
    caller: &Address,
    features: u32,
    paused: bool,
) -> Result<Option<u32>, ContractError> {
    require_admin(env, caller)?;
    if features == 0 || (features & !ALL_FEATURES) != 0 {
        return Err(ContractError::InvalidFeatureMask);
    }
    if paused {
        let current = storage::get_paused_features(env);
        let updated = current | features;
        storage::set_paused_features(env, updated);
        events::features_paused(env, caller, features, updated);
        Ok(None)
    } else {
        let op_id = queue_admin_change(env, caller, AdminOp::UnpauseFeatures(features), caller)?;
        Ok(Some(op_id))
    }
}

/// Applies a queued unpause. Must only be called from `execute_admin_change`.
pub fn apply_unpause_features(
    env: &Env,
    caller: &Address,
    features: u32,
) -> Result<(), ContractError> {
    let current = storage::get_paused_features(env);
    let updated = current & !features;
    storage::set_paused_features(env, updated);
    events::features_unpaused(env, caller, features, updated);
    Ok(())
}


/// Returns the configured admin quorum (M of N). Defaults to 1 so that
/// deployments created before the quorum feature keep working unchanged.
pub fn admin_quorum(env: &Env) -> u32 {
    storage::get_admin_quorum(env).max(1)
}

/// Counts the approvals on a pending change that still belong to current
/// admins. Approvals from admins who have since been removed are discounted.
fn effective_approvals(env: &Env, change: &AdminChange) -> u32 {
    let mut count = 0u32;
    for i in 0..change.approvals.len() {
        if let Some(approver) = change.approvals.get(i) {
            if storage::is_admin(env, &approver) {
                count += 1;
            }
        }
    }
    count
}

/// Returns `true` when `approver` has already approved `change`.
fn has_approved(change: &AdminChange, approver: &Address) -> bool {
    for i in 0..change.approvals.len() {
        if change.approvals.get(i) == Some(approver.clone()) {
            return true;
        }
    }
    false
}

/// Validates that a quorum value is reachable with the current admin set.
fn validate_quorum(env: &Env, quorum: u32) -> Result<(), ContractError> {
    if quorum == 0 || quorum > storage::admin_count(env) {
        return Err(ContractError::AdminQuorumTooLow);
    }
    Ok(())
}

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
    let eta_ledger = now_ledger.add(delay).raw();
    let eta_timestamp = now_ts.add(delay.to_seconds()).raw();
    // The proposer's queueing counts as the first approval.
    let mut approvals: Vec<Address> = Vec::new(env);
    approvals.push_back(caller.clone());
    pending.push_back((
        op_id,
        AdminChange {
            op: op.clone(),
            target: target.clone(),
            eta_ledger,
            eta_timestamp,
            approvals,
        },
    ));
    storage::save_pending_admin_changes(env, &pending);
    match op {
        AdminOp::Upgrade(wasm_hash) => {
            events::admin_change_queued_upgrade(env, caller, op_id, &wasm_hash, eta_ledger);
        }
        AdminOp::UnpauseFeatures(features) => {
            events::admin_change_queued_unpause(env, caller, op_id, features, eta_ledger);
        }
        _ => {
            events::admin_change_queued(env, caller, op_id, target, eta_ledger);
        }
    }
    Ok(op_id)
}

/// Records an admin's approval for a queued admin change.
///
/// The proposer's queueing already counts as the first approval, so a proposer
/// calling this again is rejected as a duplicate. Approvals from admins who
/// have since been removed are discounted when the quorum is evaluated.
pub fn approve_admin_change(env: &Env, admin: &Address, op_id: u32) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_admin_changes(env);
    let mut updated: Vec<(u32, AdminChange)> = Vec::new(env);
    let mut found: Option<AdminChange> = None;
    for i in 0..pending.len() {
        let entry = pending.get(i).unwrap();
        if entry.0 == op_id {
            found = Some(entry.1);
        } else {
            updated.push_back(entry);
        }
    }
    let mut change = found.ok_or(ContractError::AdminChangeNotFound)?;
    if has_approved(&change, admin) {
        return Err(ContractError::AdminAlreadyApproved);
    }
    change.approvals.push_back(admin.clone());
    let approvals = effective_approvals(env, &change);
    updated.push_back((op_id, change));
    storage::save_pending_admin_changes(env, &updated);
    events::admin_change_approved(env, admin, op_id, approvals);
    Ok(())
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
    if effective_approvals(env, &change) < admin_quorum(env) {
        return Err(ContractError::AdminQuorumTooLow);
    }
    storage::save_pending_admin_changes(env, &remaining);
    match change.op {
        AdminOp::Add => apply_add_admin(env, caller, &change.target)?,
        AdminOp::Remove => apply_remove_admin(env, caller, &change.target)?,
        AdminOp::Upgrade(wasm_hash) => apply_upgrade(env, caller, &wasm_hash)?,
        AdminOp::UnpauseFeatures(features) => apply_unpause_features(env, caller, features)?,

        AdminOp::SetQuorum(quorum) => apply_set_quorum(env, caller, quorum)?,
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
    // Removing an admin must not make the quorum unreachable.
    let remaining_admins = storage::admin_count(env) - 1;
    if admin_quorum(env) > remaining_admins {
        return Err(ContractError::AdminQuorumTooLow);
    }
    // Removing an admin must not leave any pending operation unexecutable:
    // approvals from the removed admin are discounted, so every pending
    // change must still be able to reach the quorum with the remaining set.
    let pending = storage::get_pending_admin_changes(env);
    let quorum = admin_quorum(env);
    for i in 0..pending.len() {
        let (_, change) = pending.get(i).unwrap();
        let mut effective = 0u32;
        for j in 0..change.approvals.len() {
            if let Some(approver) = change.approvals.get(j) {
                if approver != *target && storage::is_admin(env, &approver) {
                    effective += 1;
                }
            }
        }
        if effective > remaining_admins {
            // Defensive: cannot happen while quorum <= remaining_admins.
            return Err(ContractError::AdminQuorumTooLow);
        }
        if effective < quorum && remaining_admins < quorum {
            return Err(ContractError::AdminQuorumTooLow);
        }
    }
    storage::remove_admin_entry(env, target);
    events::admin_removed(env, caller, target);
    Ok(())
}

/// Applies a queued quorum change. The new quorum must be reachable with the
/// current admin set.
fn apply_set_quorum(env: &Env, caller: &Address, quorum: u32) -> Result<(), ContractError> {
    validate_quorum(env, quorum)?;
    storage::set_admin_quorum(env, quorum);
    events::admin_quorum_changed(env, caller, quorum);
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
            let remaining_admins = admins.len() - 1;
            if admin_quorum(env) > remaining_admins {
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

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use crate::constants::MIN_ADMINS_AFTER_RESIGN;
    use crate::types::{AdminChange, AdminOp};
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::{vec, BytesN};

    struct Harness<'a> {
        env: &'a Env,
        contract: Address,
        admin: Address,
    }

    fn setup(env: &Env) -> Harness<'_> {
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let admin = Address::generate(env);
        env.as_contract(&contract, || {
            storage::save_admins(env, &vec![env, admin.clone()]);
        });
        Harness {
            env,
            contract,
            admin,
        }
    }

    impl Harness<'_> {
        fn set_admins(&self, admins: &Vec<Address>) {
            self.env.as_contract(&self.contract, || {
                storage::save_admins(self.env, admins);
            });
        }

        fn admins(&self) -> Vec<Address> {
            self.env
                .as_contract(&self.contract, || storage::get_admins(self.env))
        }

        fn pending(&self) -> Vec<(u32, AdminChange)> {
            self.env.as_contract(&self.contract, || {
                storage::get_pending_admin_changes(self.env)
            })
        }

        fn block(&self, address: &Address) {
            self.env.as_contract(&self.contract, || {
                storage::block_address(self.env, address);
            });
        }

        fn add_admin(&self, caller: &Address, target: &Address) -> Result<(), ContractError> {
            self.env
                .as_contract(&self.contract, || add_admin(self.env, caller, target))
        }

        fn remove_admin(&self, caller: &Address, target: &Address) -> Result<(), ContractError> {
            self.env
                .as_contract(&self.contract, || remove_admin(self.env, caller, target))
        }

        fn queue(
            &self,
            caller: &Address,
            op: AdminOp,
            target: &Address,
        ) -> Result<u32, ContractError> {
            self.env.as_contract(&self.contract, || {
                queue_admin_change(self.env, caller, op, target)
            })
        }

        fn execute(&self, caller: &Address, op_id: u32) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                execute_admin_change(self.env, caller, op_id)
            })
        }

        fn cancel(&self, caller: &Address, op_id: u32) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                cancel_admin_change(self.env, caller, op_id)
            })
        }

        fn resign(&self, admin: &Address) -> Result<(), ContractError> {
            self.env
                .as_contract(&self.contract, || resign_admin(self.env, admin))
        }
    }

    fn addresses(env: &Env, count: u32) -> Vec<Address> {
        let mut out = Vec::new(env);
        for _ in 0..count {
            out.push_back(Address::generate(env));
        }
        out
    }

    #[test]
    fn test_mutants_access_control_owner_cancel_threshold_boundaries() {
        let cases = [(0u32, 0u32), (1, 2), (2, 5), (5, 5), (u32::MAX, 5)];
        for (threshold, count) in cases {
            let expected = threshold
                .saturating_add(RECOVERY_OVERRIDE_THRESHOLD)
                .min(count);
            if expected > 0 {
                assert!(
                    owner_cancel_permitted(expected - 1, threshold, count),
                    "one below override must remain cancellable: threshold={threshold} count={count}"
                );
            }
            assert!(
                !owner_cancel_permitted(expected, threshold, count),
                "at override must block cancellation: threshold={threshold} count={count}"
            );
            assert!(
                !owner_cancel_permitted(expected.saturating_add(1), threshold, count),
                "above override must block cancellation: threshold={threshold} count={count}"
            );
        }
        // Saturation must not panic or wrap when threshold is at u32::MAX.
        assert!(owner_cancel_permitted(4, u32::MAX, 5));
        assert!(!owner_cancel_permitted(5, u32::MAX, 5));
    }

    #[test]
    fn test_mutants_access_control_require_not_blocked_checks_every_address() {
        let env = Env::default();
        let h = setup(&env);
        let a = Address::generate(&env);
        let b = Address::generate(&env);
        let check =
            |list: &[&Address]| env.as_contract(&h.contract, || require_not_blocked(&env, list));
        assert_eq!(check(&[]), Ok(()));
        assert_eq!(check(&[&a, &b]), Ok(()));

        h.block(&b);
        assert_eq!(check(&[&a, &b]), Err(ContractError::AddressBlocked));
        assert_eq!(check(&[&b]), Err(ContractError::AddressBlocked));

        h.block(&a);
        assert_eq!(check(&[&a, &b]), Err(ContractError::AddressBlocked));
        assert_eq!(check(&[&a]), Err(ContractError::AddressBlocked));
    }

    #[test]
    fn test_mutants_access_control_require_admin_rejects_non_admin() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);
        let ok = env.as_contract(&h.contract, || require_admin(&env, &h.admin));
        assert_eq!(ok, Ok(()));
        let err = env.as_contract(&h.contract, || require_admin(&env, &stranger));
        assert_eq!(err, Err(ContractError::Unauthorized));
    }

    #[test]
    #[should_panic]
    fn test_mutants_access_control_require_owner_requires_auth() {
        let env = Env::default();
        let owner = Address::generate(&env);
        let _ = require_owner(&env, &owner);
    }

    #[test]
    #[should_panic]
    fn test_mutants_access_control_require_admin_requires_auth() {
        let env = Env::default();
        let contract = env.register(crate::FolderContract, ());
        let admin = Address::generate(&env);
        env.as_contract(&contract, || {
            storage::save_admins(&env, &vec![&env, admin.clone()]);
            let _ = require_admin(&env, &admin);
        });
    }

    #[test]
    fn test_mutants_access_control_add_admin_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        let stranger = Address::generate(&env);

        assert_eq!(
            h.add_admin(&stranger, &target),
            Err(ContractError::Unauthorized)
        );
        assert_eq!(
            h.add_admin(&h.admin, &h.admin),
            Err(ContractError::AdminAlreadyExists)
        );
        assert_eq!(h.add_admin(&h.admin, &target), Ok(()));
        assert_eq!(
            h.add_admin(&h.admin, &target),
            Err(ContractError::AdminAlreadyExists)
        );

        // MAX_ADMINS - 1 existing admins: adding reaches the cap.
        let mut admins = Vec::new(&env);
        for _ in 0..(MAX_ADMINS - 1) {
            admins.push_back(Address::generate(&env));
        }
        h.set_admins(&admins);
        let caller = admins.get(0).unwrap();
        let last_slot = Address::generate(&env);
        assert_eq!(h.add_admin(&caller, &last_slot), Ok(()));
        assert_eq!(h.admins().len(), MAX_ADMINS);

        // At the cap, adding another is rejected.
        let overflow = Address::generate(&env);
        assert_eq!(
            h.add_admin(&caller, &overflow),
            Err(ContractError::TooManyAdmins)
        );
        // Duplicate check still reports duplicate at the cap.
        assert_eq!(
            h.add_admin(&caller, &last_slot),
            Err(ContractError::AdminAlreadyExists)
        );
    }

    #[test]
    fn test_mutants_access_control_remove_admin_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let second = Address::generate(&env);
        h.add_admin(&h.admin, &second).unwrap();

        assert_eq!(
            h.remove_admin(&h.admin, &Address::generate(&env)),
            Err(ContractError::AdminNotFound)
        );
        assert_eq!(h.remove_admin(&h.admin, &second), Ok(()));
        assert_eq!(h.admins().len(), 1);

        // The last remaining admin cannot be removed.
        assert_eq!(
            h.remove_admin(&h.admin, &h.admin),
            Err(ContractError::CannotRemoveLastAdmin)
        );
    }

    #[test]
    fn test_mutants_access_control_queue_admin_change_cap_and_delays() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        let stranger = Address::generate(&env);

        assert_eq!(
            h.queue(&stranger, AdminOp::Add, &target),
            Err(ContractError::Unauthorized)
        );

        env.ledger().set_sequence_number(40);
        env.ledger().set_timestamp(2_000);

        let add_id = h.queue(&h.admin, AdminOp::Add, &target).unwrap();
        let add = h.pending().get(0).unwrap().1;
        assert_eq!(add.eta_ledger, 40u32 + ADMIN_TIMELOCK_LEDGERS.raw());
        assert_eq!(
            add.eta_timestamp,
            2_000u64 + ADMIN_TIMELOCK_LEDGERS.to_seconds().raw()
        );

        let hash = BytesN::from_array(&env, &[7u8; 32]);
        let upgrade_id = h.queue(&h.admin, AdminOp::Upgrade(hash), &target).unwrap();
        assert_ne!(add_id, upgrade_id);
        let upgrade = h.pending().get(1).unwrap().1;
        assert_eq!(upgrade.eta_ledger, 40u32 + UPGRADE_TIMELOCK_LEDGERS.raw());
        assert_eq!(
            upgrade.eta_timestamp,
            2_000u64 + UPGRADE_TIMELOCK_LEDGERS.to_seconds().raw()
        );

        // Fill the queue to its cap; one more must fail.
        h.queue(&h.admin, AdminOp::Remove, &target).unwrap();
        for _ in 3..MAX_PENDING_ADMIN_CHANGES {
            h.queue(&h.admin, AdminOp::Remove, &target).unwrap();
        }
        assert_eq!(h.pending().len(), MAX_PENDING_ADMIN_CHANGES);
        assert_eq!(
            h.queue(&h.admin, AdminOp::Remove, &target),
            Err(ContractError::AdminChangeQueueFull)
        );
    }

    #[test]
    fn test_mutants_access_control_execute_admin_change_ready_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        env.ledger().set_sequence_number(100);
        env.ledger().set_timestamp(5_000);
        let op_id = h.queue(&h.admin, AdminOp::Add, &target).unwrap();
        let change = h.pending().get(0).unwrap().1;

        assert_eq!(
            h.execute(&h.admin, op_id + 99),
            Err(ContractError::AdminChangeNotFound)
        );

        // Timestamp is authoritative: a very high ledger is not enough while
        // the wall clock is one second early.
        env.ledger().set_sequence_number(change.eta_ledger + 100);
        env.ledger().set_timestamp(change.eta_timestamp - 1);
        assert_eq!(
            h.execute(&h.admin, op_id),
            Err(ContractError::AdminChangeNotReady)
        );

        // Exactly at the timestamp is ready, even with a low ledger sequence.
        env.ledger().set_sequence_number(1);
        env.ledger().set_timestamp(change.eta_timestamp);
        assert_eq!(h.execute(&h.admin, op_id), Ok(()));
        env.as_contract(&h.contract, || {
            assert!(storage::is_admin(&env, &target));
        });
        assert_eq!(
            h.execute(&h.admin, op_id),
            Err(ContractError::AdminChangeNotFound)
        );
    }

    #[test]
    fn test_mutants_access_control_execute_legacy_ledger_change() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        let pending = vec![
            &env,
            (
                7u32,
                AdminChange {
                    op: AdminOp::Add,
                    target: target.clone(),
                    eta_ledger: 500,
                    eta_timestamp: 0,
                },
            ),
        ];
        env.as_contract(&h.contract, || {
            storage::save_pending_admin_changes(&env, &pending);
        });
        env.ledger().set_timestamp(999_999);

        env.ledger().set_sequence_number(499);
        assert_eq!(
            h.execute(&h.admin, 7),
            Err(ContractError::AdminChangeNotReady)
        );
        env.ledger().set_sequence_number(500);
        assert_eq!(h.execute(&h.admin, 7), Ok(()));
        env.as_contract(&h.contract, || {
            assert!(storage::is_admin(&env, &target));
        });
    }

    #[test]
    fn test_mutants_access_control_execute_add_and_remove_errors() {
        let env = Env::default();
        let h = setup(&env);
        env.ledger().set_sequence_number(1);
        env.ledger().set_timestamp(1_000);

        // Queued Add for an existing admin fails.
        let existing = Address::generate(&env);
        h.add_admin(&h.admin, &existing).unwrap();
        let dup_id = h.queue(&h.admin, AdminOp::Add, &existing).unwrap();
        let dup_change = h.pending().get(0).unwrap().1;
        env.ledger().set_timestamp(dup_change.eta_timestamp);
        assert_eq!(
            h.execute(&h.admin, dup_id),
            Err(ContractError::AdminAlreadyExists)
        );

        // Queued Add at MAX_ADMINS fails.
        let mut admins = Vec::new(&env);
        for _ in 0..MAX_ADMINS {
            admins.push_back(Address::generate(&env));
        }
        h.set_admins(&admins);
        let caller = admins.get(0).unwrap();
        let full_id = h
            .queue(&caller, AdminOp::Add, &Address::generate(&env))
            .unwrap();
        let full_change = h.pending().iter().find(|(id, _)| id == full_id).unwrap().1;
        env.ledger().set_timestamp(full_change.eta_timestamp);
        assert_eq!(
            h.execute(&caller, full_id),
            Err(ContractError::TooManyAdmins)
        );

        // Queued Remove of a non-admin fails.
        h.set_admins(&vec![&env, caller.clone()]);
        let missing_id = h
            .queue(&caller, AdminOp::Remove, &Address::generate(&env))
            .unwrap();
        let missing_change = h
            .pending()
            .iter()
            .find(|(id, _)| id == missing_id)
            .unwrap()
            .1;
        env.ledger().set_timestamp(missing_change.eta_timestamp);
        assert_eq!(
            h.execute(&caller, missing_id),
            Err(ContractError::AdminNotFound)
        );

        // Queued Remove of the last admin fails.
        let last_id = h.queue(&caller, AdminOp::Remove, &caller).unwrap();
        let last_change = h.pending().iter().find(|(id, _)| id == last_id).unwrap().1;
        env.ledger().set_timestamp(last_change.eta_timestamp);
        assert_eq!(
            h.execute(&caller, last_id),
            Err(ContractError::CannotRemoveLastAdmin)
        );
    }

    #[test]
    fn test_mutants_access_control_execute_remove_succeeds_and_keeps_other_pending() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        h.add_admin(&h.admin, &target).unwrap();
        env.ledger().set_sequence_number(10);
        env.ledger().set_timestamp(2_000);

        let first = h
            .queue(&h.admin, AdminOp::Add, &Address::generate(&env))
            .unwrap();
        let remove_id = h.queue(&h.admin, AdminOp::Remove, &target).unwrap();
        env.ledger().set_timestamp(10_000_000);
        assert_eq!(h.execute(&h.admin, remove_id), Ok(()));

        let remaining = h.pending();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining.get(0).unwrap().0, first);
        env.as_contract(&h.contract, || {
            assert!(!storage::is_admin(&env, &target));
        });
    }

    #[test]
    fn test_mutants_access_control_cancel_admin_change_removes_only_target() {
        let env = Env::default();
        let h = setup(&env);
        let target = Address::generate(&env);
        let stranger = Address::generate(&env);
        assert_eq!(h.cancel(&stranger, 1), Err(ContractError::Unauthorized));
        assert_eq!(
            h.cancel(&h.admin, 999),
            Err(ContractError::AdminChangeNotFound)
        );

        let first = h.queue(&h.admin, AdminOp::Add, &target).unwrap();
        let second = h.queue(&h.admin, AdminOp::Add, &target).unwrap();
        assert_eq!(h.cancel(&h.admin, first), Ok(()));
        let remaining = h.pending();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining.get(0).unwrap().0, second);
        assert_eq!(
            h.execute(&h.admin, first),
            Err(ContractError::AdminChangeNotFound)
        );
    }

    #[test]
    fn test_mutants_access_control_resign_admin_quorum_boundary() {
        let env = Env::default();
        let h = setup(&env);
        let min = MIN_ADMINS_AFTER_RESIGN;
        assert!(min >= 1);

        // At exactly the minimum, resigning is refused.
        let at_min = addresses(&env, min);
        h.set_admins(&at_min);
        let caller = at_min.get(0).unwrap();
        assert_eq!(h.resign(&caller), Err(ContractError::AdminQuorumTooLow));

        // One above the minimum, resigning removes only the caller.
        let at_min_plus_one = addresses(&env, min + 1);
        h.set_admins(&at_min_plus_one);
        let middle = at_min_plus_one.get((min / 2) as u32).unwrap();
        assert_eq!(h.resign(&middle), Ok(()));
        let left = h.admins();
        assert_eq!(left.len(), min);
        assert!(!left.contains(&middle));
        for admin in at_min_plus_one.iter() {
            if admin != middle {
                assert!(left.contains(&admin));
            }
        }
    }

    #[test]
    fn test_mutants_access_control_resign_admin_rejects_non_admin() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);
        assert_eq!(h.resign(&stranger), Err(ContractError::Unauthorized));
    }
}
