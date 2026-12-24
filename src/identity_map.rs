use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env, Map, String, Symbol, Vec};

use crate::access_control::{require_admin, require_not_blocked, require_owner};
use crate::constants::{
    MAX_LEASE_HORIZON_SECS, MAX_RECORDS, MAX_REVOKE_REASON, MIN_REVEAL_DELAY, REVEAL_WINDOW,
    SPONSOR_CLAIM_WINDOW_LEDGERS, SPONSOR_MAX_CLAIMS_PER_WINDOW,
};
use crate::errors::ContractError;
use crate::events;
use crate::pricing;
use crate::storage;
use crate::time::{Ledgers, Seconds};
use crate::types::{ClaimCommitment, FolderLease, Revocation};
use crate::types::{Limits, ResolveResult, ResolveStatus};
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
    let now = Seconds::now(env);
    let expiry = Seconds(expiry);
    if now < expiry {
        return LeaseState::Active;
    }
    // The grace period is snapshotted per name at claim/renewal time so that
    // later config changes are never retroactive. Legacy `FolderExpiry` entries
    // written before the snapshot existed fall back to the current config.
    // Leases granted before leases were disabled keep expiring, with no grace.
    let grace = storage::get_folder_lease(env, folder_name)
        .map(|lease| lease.grace_secs)
        .or_else(|| storage::get_lease_config(env).map(|c| c.grace_secs))
        .unwrap_or(0);
    if now < expiry.saturating_add(Seconds(grace)) {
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

/// Resolves `folder_name` to its owner only when the lease is `Active`.
pub fn resolve(env: &Env, folder_name: &String) -> Option<Address> {
    if storage::get_revocation(env, folder_name).is_some() {
        return None;
    }
    match lease_state(env, folder_name) {
        LeaseState::Active => storage::get_folder_owner(env, folder_name),
        _ => None,
    }
}

/// Reverse lookup: returns the Folder name owned by `owner` when it is active.
pub fn reverse(env: &Env, owner: &Address) -> Option<String> {
    let folder_name = storage::get_owner_folder(env, owner)?;
    if storage::get_revocation(env, &folder_name).is_some() {
        return None;
    }
    match lease_state(env, &folder_name) {
        LeaseState::Active => Some(folder_name),
        _ => None,
    }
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
    claim(env, owner, owner, folder_name).map(|_| ())
}

/// Claim paid by `sponsor` and owned by `owner`; both must authorize.
///
/// The owner's signature covers `deadline_ledger` (and `max_fee`), so a
/// sponsor cannot submit the claim after the owner's intent has expired.
/// Sponsors are also rate limited per ledger window to bound bot-driven
/// squatting.
pub fn sponsored_claim(
    env: &Env,
    sponsor: &Address,
    owner: &Address,
    folder_name: &String,
    max_fee: i128,
    deadline_ledger: u32,
) -> Result<(), ContractError> {
    sponsor.require_auth();
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) || storage::is_blocked(env, sponsor) {
        return Err(ContractError::AddressBlocked);
    }
    let now = Ledgers::now(env);
    if now > Ledgers(deadline_ledger) {
        return Err(ContractError::SponsorshipExpired);
    }
    let fee = pricing::quote_claim(env, folder_name)?;
    if fee.amount > max_fee {
        return Err(ContractError::FeeExceedsMax);
    }
    storage::record_sponsor_claim(
        env,
        sponsor,
        now,
        SPONSOR_CLAIM_WINDOW_LEDGERS,
        SPONSOR_MAX_CLAIMS_PER_WINDOW,
    )?;
    let fee_paid = claim(env, sponsor, owner, folder_name)?;
    events::claim_sponsored(env, sponsor, owner, folder_name, fee_paid);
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
    require_not_blocked(env, &[owner])?;
    storage::set_claim_commit(
        env,
        owner,
        &ClaimCommitment {
            commitment: commitment.clone(),
            ledger: Ledgers::now(env).0,
        },
    );
    events::claim_committed(env, owner);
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
    let now = Ledgers::now(env);
    let committed = Ledgers(commit.ledger);
    if now < committed.saturating_add(Ledgers(MIN_REVEAL_DELAY)) {
        return Err(ContractError::RevealTooEarly);
    }
    if now > committed.saturating_add(Ledgers(REVEAL_WINDOW)) {
        return Err(ContractError::CommitmentNotFound);
    }
    if claim_commitment(env, owner, folder_name, salt) != commit.commitment {
        return Err(ContractError::CommitmentMismatch);
    }
    storage::remove_claim_commit(env, owner);
    claim(env, owner, owner, folder_name).map(|_| ())
}

/// Runs the claim plan and returns the fee actually charged, as reported by
/// the receipt from `pricing::collect_fee`.
fn claim(
    env: &Env,
    payer: &Address,
    owner: &Address,
    folder_name: &String,
) -> Result<i128, ContractError> {
    let plan = check_claim(env, owner, folder_name)?;
    Ok(apply_claim(env, payer, owner, folder_name, plan))
}

/// Result of a successful `check_claim`: the clean-up, the fee quote and the
/// lease expiry `apply_claim` has to write. Holding one means every claim rule
/// passed and every fallible value is already computed.
pub(crate) struct ClaimPlan {
    /// The owner's own released name, to drop before the new claim.
    release_current: Option<String>,
    /// Previous holder of `folder_name`, whose released mapping is dropped.
    release_previous: Option<Address>,
    /// Lease expiry for the new name, when leases are enabled.
    expiry: Option<u64>,
    /// Fee quote snapshot (token, treasury, amount) for this claim.
    fee: pricing::FeeQuote,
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
            Seconds::now(env)
                .checked_add(Seconds(lease.period_secs))
                .ok_or(ContractError::InvalidRenewal)?
                .0,
        ),
        None => None,
    };
    let fee = pricing::quote_claim(env, folder_name)?;
    Ok(ClaimPlan {
        release_current,
        release_previous,
        expiry,
        fee,
    })
}

/// Write phase of a claim: collects the quoted fee, writes the mappings and
/// emits `folder_cl`. Infallible: every fallible value was computed by
/// `check_claim`. Only call it with a plan from `check_claim` in the same
/// invocation, after the caller's `require_auth`. Returns the amount charged.
pub(crate) fn apply_claim(
    env: &Env,
    payer: &Address,
    owner: &Address,
    folder_name: &String,
    plan: ClaimPlan,
) -> i128 {
    if let Some(current) = plan.release_current {
        storage::remove_folder(env, &current, owner);
    }
    if let Some(previous) = plan.release_previous {
        // Drops the previous owner's stale reverse mapping as well.
        storage::remove_folder(env, folder_name, &previous);
    }
    storage::remove_claim_commit(env, owner);
    let expiry = plan.expiry;

    // Covered by the payer's require_auth. A failed transfer aborts the whole
    // invocation, so no name mapping is written.
    let fee_paid = pricing::collect_fee(env, payer, &plan.fee);

    storage::set_folder_owner(env, folder_name, owner);
    if let Some(expiry) = expiry {
        let grace_secs = storage::get_lease_config(env)
            .map(|lease| lease.grace_secs)
            .unwrap_or(0);
        storage::set_folder_expiry(env, folder_name, expiry);
        storage::set_folder_lease(env, folder_name, &FolderLease { expiry, grace_secs });
    }
    events::folder_claimed(env, owner, folder_name, fee_paid, expiry);
    fee_paid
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

    let extra = Seconds(lease.period_secs)
        .checked_mul(periods as u64)
        .ok_or(ContractError::InvalidRenewal)?;
    let new_expiry = Seconds(expiry)
        .checked_add(extra)
        .ok_or(ContractError::InvalidRenewal)?;
    // Cap the renewal horizon so pricing policy stays enforceable: a holder
    // cannot lock in a name for centuries at today's price.
    let now = env.ledger().timestamp();
    if new_expiry.raw().saturating_sub(now) > MAX_LEASE_HORIZON_SECS {
        return Err(ContractError::InvalidRenewal);
    }
    let mut quote = pricing::quote_claim(env, &folder_name)?;
    quote.amount = quote
        .amount
        .checked_mul(periods as i128)
        .ok_or(ContractError::InvalidRenewal)?;
    let fee_paid = pricing::collect_fee(env, owner, &quote);
    storage::set_folder_expiry(env, &folder_name, new_expiry.raw());
    // Persist the grace snapshot so a later config change cannot shorten the
    // grace period of this name.
    storage::set_folder_lease(
        env,
        &folder_name,
        &FolderLease {
            expiry: new_expiry.raw(),
            grace_secs: lease.grace_secs,
        },
    );
    events::folder_renewed(env, owner, &folder_name, new_expiry.raw(), fee_paid);
    Ok(new_expiry.raw())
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

/// Maximum number of seconds ahead of `now` a lease may be renewed to.
pub fn max_lease_horizon_secs() -> u64 {
    MAX_LEASE_HORIZON_SECS
}

/// Contract limits exposed to clients, including the lease renewal horizon.
pub fn get_limits(env: &Env) -> Limits {
    Limits {
        min_folder_label_len: crate::constants::MIN_FOLDER_LABEL_LEN,
        max_folder_name_len: crate::constants::MAX_FOLDER_NAME_LEN,
        folder_suffix: String::from_bytes(env, crate::constants::FOLDER_SUFFIX),
        min_ipfs_cid_len: crate::constants::MIN_IPFS_CID_LEN,
        max_ipfs_cid_len: crate::constants::MAX_IPFS_CID_LEN,
        metadata_uri_scheme: String::from_bytes(env, crate::constants::METADATA_URI_SCHEME),
        max_metadata_uri_len: crate::constants::MAX_METADATA_URI_LEN,
        max_templates: crate::constants::MAX_TEMPLATES,
        max_admins: crate::constants::MAX_ADMINS,
        day_in_ledgers: crate::constants::DAY_IN_LEDGERS,
        seconds_per_day: crate::constants::SECONDS_PER_DAY,
        min_reveal_delay_ledgers: crate::constants::MIN_REVEAL_DELAY,
        reveal_window_ledgers: crate::constants::REVEAL_WINDOW,
        admin_timelock_ledgers: crate::constants::ADMIN_TIMELOCK_LEDGERS,
        admin_timelock_secs: crate::constants::ADMIN_TIMELOCK_SECS,
        recovery_delay_secs: crate::constants::RECOVERY_DELAY_SECS,
        max_update_interval_ledgers: crate::constants::MAX_UPDATE_INTERVAL_LEDGERS,
        persistent_bump_amount: crate::constants::PERSISTENT_BUMP_AMOUNT,
        persistent_lifetime_threshold: crate::constants::PERSISTENT_LIFETIME_THRESHOLD,
        instance_bump_amount: crate::constants::INSTANCE_BUMP_AMOUNT,
        instance_lifetime_threshold: crate::constants::INSTANCE_LIFETIME_THRESHOLD,
        max_lease_horizon_secs: MAX_LEASE_HORIZON_SECS,
        min_reveal_delay: crate::constants::MIN_REVEAL_DELAY,
        reveal_window: crate::constants::REVEAL_WINDOW,
        recovery_delay: crate::constants::RECOVERY_DELAY,
        max_guardians: crate::constants::MAX_GUARDIANS,
        max_cid_history: crate::constants::MAX_CID_HISTORY,
    }
}

/// Admin removal of an abusive or impersonating name. Deletes both identity
/// mappings, every owner-scoped record (portfolio token, template selection,
/// guardians, pending claim commit, in-flight recovery), every name-scoped
/// record (text records, payment address), decrements the template usage
/// counter, burns the portfolio token and reserves the name under `Revoked`
/// so nobody (the admin included) can claim it. The former owner may claim a
/// different name.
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

    // Cancel any in-flight recovery for the owner before its state is wiped,
    // so it can never execute and resurrect a half-deleted identity.
    let recovery_cancelled = crate::recovery::cancel_for_owner(env, &owner);

    // Decrement the usage counter for the owner's template, if any.
    let template_decremented = if let Some(template_id) = storage::get_owner_template(env, &owner) {
        storage::decrement_template_usage(env, template_id);
        true
    } else {
        false
    };

    // Burn the portfolio token: drop the TokenOwner mapping without reusing
    // the token id (NextTokenId is left untouched).
    let token_burned = storage::remove_token_owner(env, &owner);

    // Delete every owner-scoped and name-scoped record.
    storage::remove_folder(env, folder_name, &owner);
    storage::remove_owner_records(env, &owner);
    storage::clear_portfolio_status(env, &owner);
    storage::remove_name_records(env, folder_name);
    storage::set_revocation(
        env,
        folder_name,
        &Revocation {
            admin: admin.clone(),
            reason_code,
            ledger: Ledgers::now(env).0,
        },
    );

    if token_burned {
        events::port_burn(env, &owner);
    }
    events::folder_revoked(
        env,
        admin,
        folder_name,
        &owner,
        reason_code,
        recovery_cancelled,
        template_decremented,
        token_burned,
    );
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
    require_not_blocked(env, &[payment])?;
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
        if keys.len() >= crate::constants::MAX_RECORDS {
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
