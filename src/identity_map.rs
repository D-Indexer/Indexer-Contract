use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env, Map, String, Symbol};

use crate::access_control::{require_admin, require_owner};
use crate::constants::{MAX_RECORDS, MAX_REVOKE_REASON, MIN_REVEAL_DELAY, REVEAL_WINDOW};
use crate::errors::ContractError;
use crate::events;
use crate::pricing;
use crate::storage;
use crate::types::{ClaimCommitment, FolderLease, Revocation};
use crate::validation;

/// Lease state of a Folder name that has an owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeaseState {
    /// Permanent, or leased and not yet expired.
    Active,
    /// Expired but inside the grace period: only the owner can renew.
    Grace,
    /// Expired and past the grace period: anyone can claim it.
    Released,
}

pub fn lease_state(env: &Env, folder_name: &String) -> LeaseState {
    let Some(expiry) = storage::get_folder_expiry(env, folder_name) else {
        return LeaseState::Active;
    };
    let now = env.ledger().timestamp();
    if now < expiry {
        return LeaseState::Active;
    }
    // The grace period is snapshotted per name at claim/renewal time so that
    // later config changes are never retroactive. Legacy `FolderExpiry` entries
    // written before the snapshot existed fall back to the current config.
    let grace = storage::get_folder_lease(env, folder_name)
        .map(|lease| lease.grace_secs)
        .or_else(|| storage::get_lease_config(env).map(|c| c.grace_secs))
        .unwrap_or(0);
    if now < expiry.saturating_add(grace) {
        LeaseState::Grace
    } else {
        LeaseState::Released
    }
}

/// Single lease- and revocation-aware resolver for name-based reads.
///
/// Maps the lease state to the public error contract:
/// - active -> `Ok(owner)`
/// - grace -> `Err(FolderExpired)`
/// - released -> `Err(FolderNotFound)`
/// - revoked -> `Err(FolderRevoked)`
pub fn active_owner(env: &Env, folder_name: &String) -> Result<Address, ContractError> {
    if storage::get_revocation(env, folder_name).is_some() {
        return Err(ContractError::FolderRevoked);
    }
    let owner = storage::get_folder_owner(env, folder_name).ok_or(ContractError::FolderNotFound)?;
    match lease_state(env, folder_name) {
        LeaseState::Active => Ok(owner),
        LeaseState::Grace => Err(ContractError::FolderExpired),
        LeaseState::Released => Err(ContractError::FolderNotFound),
    }
}

/// Status of a folder name as seen by integrators: the lease state when the
/// name has an owner, `Revoked` when it is reserved by an admin, and `Unknown`
/// when nobody owns it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResolveStatus {
    Active,
    Grace,
    Released,
    Revoked,
    Unknown,
}

/// Result of `resolve_with_status`: the current owner (only for `Active`
/// names) together with the state and, for leased names, the lease expiry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveResult {
    pub owner: Option<Address>,
    pub status: ResolveStatus,
    pub expiry: Option<u64>,
}

/// Resolves `folder_name` to its owner only when the lease is `Active`, and
/// reports the state and expiry so integrators can tell the cases apart.
pub fn resolve_with_status(env: &Env, folder_name: &String) -> ResolveResult {
    let expiry = storage::get_folder_expiry(env, folder_name);
    if storage::get_revocation(env, folder_name).is_some() {
        return ResolveResult {
            owner: None,
            status: ResolveStatus::Revoked,
            expiry: None,
        };
    }
    let Some(owner) = storage::get_folder_owner(env, folder_name) else {
        return ResolveResult {
            owner: None,
            status: ResolveStatus::Unknown,
            expiry: None,
        };
    };
    let status = match lease_state(env, folder_name) {
        LeaseState::Active => ResolveStatus::Active,
        LeaseState::Grace => ResolveStatus::Grace,
        LeaseState::Released => ResolveStatus::Released,
    };
    let owner = if status == ResolveStatus::Active {
        Some(owner)
    } else {
        None
    };
    ResolveResult {
        owner,
        status,
        expiry,
    }
}

pub fn claim_folder(env: &Env, owner: &Address, folder_name: &String) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }
    claim(env, owner, owner, folder_name)
}

/// Claim paid by `sponsor` and owned by `owner`; both must authorize.
pub fn sponsored_claim(
    env: &Env,
    sponsor: &Address,
    owner: &Address,
    folder_name: &String,
) -> Result<(), ContractError> {
    sponsor.require_auth();
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) || storage::is_blocked(env, sponsor) {
        return Err(ContractError::AddressBlocked);
    }
    claim(env, sponsor, owner, folder_name)?;
    events::claim_sponsored(env, sponsor, owner, folder_name);
    Ok(())
}

/// `sha256(folder_name_bytes || salt || owner_xdr)`. Binding the owner means a
/// commitment copied from the ledger cannot be revealed by anyone else.
pub fn claim_commitment(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    salt: &BytesN<32>,
) -> BytesN<32> {
    let mut preimage = Bytes::new(env);
    preimage.append(&folder_name.to_bytes());
    preimage.append(&Bytes::from(salt.clone()));
    preimage.append(&owner.clone().to_xdr(env));
    env.crypto().sha256(&preimage).into()
}

/// Phase 1 of a front-running-resistant claim: records a commitment that
/// hides the name. A new commit replaces the owner's previous one.
pub fn commit_claim(
    env: &Env,
    owner: &Address,
    commitment: &BytesN<32>,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    storage::set_claim_commit(
        env,
        owner,
        &ClaimCommitment {
            commitment: commitment.clone(),
            ledger: env.ledger().sequence(),
        },
    );
    Ok(())
}

/// Phase 2: opens the owner's commitment and runs the normal claim path. The
/// commit is consumed; if the claim fails the whole call reverts and the
/// commit is kept.
pub fn reveal_claim(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    salt: &BytesN<32>,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    let commit = storage::get_claim_commit(env, owner).ok_or(ContractError::CommitmentNotFound)?;
    let now = env.ledger().sequence();
    if now < commit.ledger.saturating_add(MIN_REVEAL_DELAY) {
        return Err(ContractError::RevealTooEarly);
    }
    if now > commit.ledger.saturating_add(REVEAL_WINDOW) {
        return Err(ContractError::CommitmentNotFound);
    }
    if claim_commitment(env, owner, folder_name, salt) != commit.commitment {
        return Err(ContractError::CommitmentMismatch);
    }
    storage::remove_claim_commit(env, owner);
    claim(env, owner, owner, folder_name)
}

fn claim(
    env: &Env,
    payer: &Address,
    owner: &Address,
    folder_name: &String,
) -> Result<(), ContractError> {
    let plan = check_claim(env, owner, folder_name)?;
    apply_claim(env, payer, owner, folder_name, plan);
    Ok(())
}

/// Result of a successful `check_claim`: the clean-up and lease expiry
/// `apply_claim` has to write. Holding one means every claim rule passed.
pub(crate) struct ClaimPlan {
    /// The owner's own released name, to drop before the new claim.
    release_current: Option<String>,
    /// Previous holder of `folder_name`, whose released mapping is dropped.
    release_previous: Option<Address>,
    /// Lease expiry for the new name, when leases are enabled.
    expiry: Option<u64>,
}

/// Validation phase of a claim: checks every rule without writing to
/// storage. Reads extend the TTL of entries they touch, nothing else.
pub(crate) fn check_claim(
    env: &Env,
    owner: &Address,
    folder_name: &String,
) -> Result<ClaimPlan, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    if storage::get_revocation(env, folder_name).is_some() {
        return Err(ContractError::FolderRevoked);
    }
    let mut release_current = None;
    if let Some(current) = storage::get_owner_folder(env, owner) {
        match lease_state(env, &current) {
            LeaseState::Released => release_current = Some(current),
            _ => return Err(ContractError::FolderAlreadyClaimed),
        }
    }
    let mut release_previous = None;
    if let Some(previous) = storage::get_folder_owner(env, folder_name) {
        match lease_state(env, folder_name) {
            LeaseState::Released => release_previous = Some(previous),
            _ => return Err(ContractError::FolderNameTaken),
        }
    }
    let expiry = match storage::get_lease_config(env) {
        Some(lease) => Some(
            env.ledger()
                .timestamp()
                .checked_add(lease.period_secs)
                .ok_or(ContractError::InvalidRenewal)?,
        ),
        None => None,
    };
    Ok(ClaimPlan {
        release_current,
        release_previous,
        expiry,
    })
}

/// Write phase of a claim: charges the fee, writes the mappings and emits
/// `folder_cl`. Only call it with a plan from `check_claim` in the same
/// invocation, after the caller's `require_auth`.
pub(crate) fn apply_claim(
    env: &Env,
    payer: &Address,
    owner: &Address,
    folder_name: &String,
    plan: ClaimPlan,
) {
    if let Some(current) = plan.release_current {
        storage::remove_folder(env, &current, owner);
    }
    if let Some(previous) = plan.release_previous {
        // Drops the previous owner's stale reverse mapping as well.
        storage::remove_folder(env, folder_name, &previous);
    }

    // Covered by the payer's require_auth. A failed transfer aborts the whole
    // invocation, so no name mapping is written.
    let fee_paid = pricing::quote_claim(env, folder_name)?;
    pricing::charge(env, payer, fee_paid);

    storage::set_folder_owner(env, folder_name, owner);
    if let Some(lease) = storage::get_lease_config(env) {
        let expiry = env
            .ledger()
            .timestamp()
            .checked_add(lease.period_secs)
            .ok_or(ContractError::InvalidRenewal)?;
        storage::set_folder_expiry(env, folder_name, expiry);
        storage::set_folder_lease(
            env,
            folder_name,
            &FolderLease {
                expiry,
                grace_secs: lease.grace_secs,
            },
        );
    }
    events::folder_claimed(env, owner, folder_name, fee_paid);
}

/// Extends the owner's lease by `periods` lease periods, counted from the
/// current expiry. Allowed before expiry and during the grace period.
pub fn renew_folder(env: &Env, owner: &Address, periods: u32) -> Result<u64, ContractError> {
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }
    let lease = storage::get_lease_config(env).ok_or(ContractError::LeasesDisabled)?;
    if periods == 0 {
        return Err(ContractError::InvalidRenewal);
    }
    let folder_name = storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    // Names claimed in permanent mode have no expiry and cannot be renewed.
    let expiry =
        storage::get_folder_expiry(env, &folder_name).ok_or(ContractError::InvalidRenewal)?;
    if let LeaseState::Released = lease_state(env, &folder_name) {
        return Err(ContractError::FolderNotFound);
    }

    let new_expiry = lease
        .period_secs
        .checked_mul(periods as u64)
        .and_then(|extra| expiry.checked_add(extra))
        .ok_or(ContractError::InvalidRenewal)?;
    let fee = pricing::quote_claim(env, &folder_name)?
        .checked_mul(periods as i128)
        .ok_or(ContractError::InvalidRenewal)?;
    pricing::charge(env, owner, fee);
    storage::set_folder_expiry(env, &folder_name, new_expiry);
    // Persist the grace snapshot so a later config change cannot shorten the
    // grace period of this name.
    storage::set_folder_lease(
        env,
        &folder_name,
        &FolderLease {
            expiry: new_expiry,
            grace_secs: lease.grace_secs,
        },
    );
    events::folder_renewed(env, owner, &folder_name, new_expiry);
    Ok(new_expiry)
}

pub fn get_folder(env: &Env, folder_name: &String) -> Result<Address, ContractError> {
    active_owner(env, folder_name)
}

pub fn get_identity(env: &Env, owner: &Address) -> Result<String, ContractError> {
    let folder_name = storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)?;
    active_owner(env, &folder_name)?;
    Ok(folder_name)
}

pub fn get_folder_expiry(env: &Env, folder_name: &String) -> Option<u64> {
    storage::get_folder_expiry(env, folder_name)
}

/// Admin removal of an abusive or impersonating name. Deletes both identity
/// mappings and the owner's portfolio, template selection and pending
/// recovery, then reserves the name under `Revoked` so nobody (the admin
/// included) can claim it. The former owner may claim a different name.
pub fn revoke_folder(
    env: &Env,
    admin: &Address,
    folder_name: &String,
    reason_code: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if reason_code == 0 || reason_code > MAX_REVOKE_REASON {
        return Err(ContractError::InvalidReasonCode);
    }
    let owner = storage::get_folder_owner(env, folder_name).ok_or(ContractError::FolderNotFound)?;

    storage::remove_folder(env, folder_name, &owner);
    storage::remove_owner_records(env, &owner);
    storage::set_revocation(
        env,
        folder_name,
        &Revocation {
            admin: admin.clone(),
            reason_code,
            ledger: env.ledger().sequence(),
        },
    );
    events::folder_revoked(env, admin, folder_name, &owner, reason_code);
    Ok(())
}

fn owned_folder(env: &Env, owner: &Address) -> Result<String, ContractError> {
    require_owner(env, owner)?;
    storage::get_owner_folder(env, owner).ok_or(ContractError::FolderNotFound)
}

// ── Payment address ───────────────────────────────────────────────────────────

pub fn set_payment_address(
    env: &Env,
    owner: &Address,
    payment: &Address,
) -> Result<(), ContractError> {
    let folder_name = owned_folder(env, owner)?;
    storage::set_payment_address(env, &folder_name, payment);
    events::payment_address_set(env, owner, &folder_name, payment);
    Ok(())
}

pub fn clear_payment_address(env: &Env, owner: &Address) -> Result<(), ContractError> {
    let folder_name = owned_folder(env, owner)?;
    storage::remove_payment_address(env, &folder_name);
    events::payment_address_cleared(env, owner, &folder_name);
    Ok(())
}

/// Returns the payment address stored for `folder_name`, if any.
pub fn get_payment_address(env: &Env, folder_name: &String) -> Option<Address> {
    storage::get_payment_address(env, folder_name)
}

/// Returns the Folder's payment address, falling back to its owner.
pub fn resolve_payment(env: &Env, folder_name: &String) -> Result<Address, ContractError> {
    let owner = get_folder(env, folder_name)?;
    Ok(storage::get_payment_address(env, folder_name).unwrap_or(owner))
}

// ── Text records ──────────────────────────────────────────────────────────────

pub fn set_record(
    env: &Env,
    owner: &Address,
    key: &Symbol,
    value: &String,
) -> Result<(), ContractError> {
    let folder_name = owned_folder(env, owner)?;
    validation::require_valid_record_key(env, key)?;
    validation::require_valid_record_value(value)?;
    let mut keys = storage::get_record_keys(env, &folder_name);
    if !keys.contains(key) {
        if keys.len() >= MAX_RECORDS {
            return Err(ContractError::RecordLimitReached);
        }
        keys.push_back(key.clone());
        storage::set_record_keys(env, &folder_name, &keys);
    }
    storage::set_record(env, &folder_name, key, value);
    events::record_set(env, owner, &folder_name, key, value);
    Ok(())
}

pub fn remove_record(env: &Env, owner: &Address, key: &Symbol) -> Result<(), ContractError> {
    let folder_name = owned_folder(env, owner)?;
    let mut keys = storage::get_record_keys(env, &folder_name);
    let index = keys
        .first_index_of(key)
        .ok_or(ContractError::RecordNotFound)?;
    keys.remove(index);
    storage::set_record_keys(env, &folder_name, &keys);
    storage::remove_record(env, &folder_name, key);
    events::record_removed(env, owner, &folder_name, key);
    Ok(())
}

pub fn get_record(env: &Env, folder_name: &String, key: &Symbol) -> Result<String, ContractError> {
    get_folder(env, folder_name)?;
    storage::get_record(env, folder_name, key).ok_or(ContractError::RecordNotFound)
}

/// Lists the keys of every text record set on `folder_name`.
pub fn get_record_keys(env: &Env, folder_name: &String) -> Result<Vec<Symbol>, ContractError> {
    get_folder(env, folder_name)?;
    Ok(storage::get_record_keys(env, folder_name))
}

pub fn get_records(env: &Env, folder_name: &String) -> Result<Map<Symbol, String>, ContractError> {
    get_folder(env, folder_name)?;
    let mut records = Map::new(env);
    for key in storage::get_record_keys(env, folder_name).iter() {
        if let Some(value) = storage::get_record(env, folder_name, &key) {
            records.set(key, value);
        }
    }
    Ok(records)
}
