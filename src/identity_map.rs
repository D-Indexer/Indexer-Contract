use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env, Map, String, Symbol, Vec};

use crate::access_control::{require_admin, require_not_blocked, require_owner};
use crate::constants::{
    MAX_CONNECTIONS_PER_OWNER, MAX_LEASE_HORIZON_SECS, MAX_RECORDS, MAX_REVOKE_REASON, MAX_TTL_LEDGERS, MIN_REVEAL_DELAY,
    REVEAL_WINDOW, SPONSOR_CLAIM_WINDOW_LEDGERS, SPONSOR_MAX_CLAIMS_PER_WINDOW,
};
use crate::errors::ContractError;
use crate::events;
use crate::pricing;
use crate::storage;
use crate::time::{Ledgers, Seconds};
use crate::types::{Limits, ClaimCommitment, Connection, ConnectionRequest, FolderLease, Revocation};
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

/// Returns the owner of `folder_name` only when the name is active: it has an
/// owner, is not revoked, and its lease is neither in grace nor released.
/// Returns `None` for every other state.
pub fn active_owner_opt(env: &Env, folder_name: &String) -> Option<Address> {
    if storage::get_revocation(env, folder_name).is_some() {
        return None;
    }
    let owner = storage::get_folder_owner(env, folder_name)?;
    match lease_state(env, folder_name) {
        LeaseState::Active => Some(owner),
        LeaseState::Grace | LeaseState::Released => None,
    }
}

/// Resolves `referrer_name` to the address that should receive a referral
/// rebate for a claim made by `owner`.
///
/// Rejects self-referral (the referrer resolving to `owner`) and referrers
/// that do not hold an active Folder (unknown, revoked, expired or released).
pub fn resolve_referrer(
    env: &Env,
    referrer_name: &String,
    owner: &Address,
) -> Result<Address, ContractError> {
    let referrer = active_owner_opt(env, referrer_name).ok_or(ContractError::FolderNotFound)?;
    if &referrer == owner {
        return Err(ContractError::SelfReferral);
    }
    Ok(referrer)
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
    // Per-sponsor throughput limit, keyed by the sponsor so one sponsor's
    // activity never consumes another sponsor's budget.
    enforce_claim_limit(env, Some(sponsor))?;
    let fee_paid = claim(env, sponsor, owner, folder_name)?;
    events::claim_sponsored(env, sponsor, owner, folder_name, fee_paid);
    Ok(())
}

/// Enforces the global and (when `sponsor` is set) per-sponsor claim
/// throughput limits for the current ledger window.
///
/// Counters live in temporary storage under bucketed keys
/// (`ClaimBucket(window_id)`), so writes spread across keys and expire on
/// their own. When `window_ledgers` is 0 the limits are disabled and nothing
/// is written. Returns `ClaimLimitExceeded` when either limit is reached.
fn enforce_claim_limit(env: &Env, sponsor: Option<&Address>) -> Result<(), ContractError> {
    let Some(config) = storage::get_claim_limit_config(env) else {
        return Ok(());
    };
    if config.window_ledgers == 0 {
        return Ok(());
    }
    let window = config.window_ledgers;
    let window_id = Ledgers::now(env).0 / window;
    let ttl = window.saturating_add(1);
    if config.max_claims_per_window > 0 {
        let count = storage::increment_claim_bucket(env, None, window_id, ttl);
        if count > config.max_claims_per_window {
            return Err(ContractError::ClaimLimitExceeded);
        }
    }
    if let Some(sponsor) = sponsor {
        if config.max_sponsor_claims_per_window > 0 {
            let count = storage::increment_claim_bucket(env, Some(sponsor), window_id, ttl);
            if count > config.max_sponsor_claims_per_window {
                return Err(ContractError::ClaimLimitExceeded);
            }
        }
    }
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
    pub(crate) expiry: Option<u64>,
    /// Fee quote snapshot (token, treasury, amount) for this claim.
    pub(crate) fee: pricing::FeeQuote,
    /// Optional custom persistent-entry TTL (in ledgers) requested at claim
    /// time, already validated against the network maximum.
    ttl_ledgers: Option<u32>,
}

/// Validation phase of a claim: checks every rule without writing to
/// storage. Reads extend the TTL of entries they touch, nothing else.
pub(crate) fn check_claim(
    env: &Env,
    owner: &Address,
    folder_name: &String,
) -> Result<ClaimPlan, ContractError> {
    check_claim_with_ttl(env, owner, folder_name, None)
}

/// Same as `check_claim`, but lets the caller request a custom persistent
/// entry TTL (in ledgers) bounded by the network maximum.
pub(crate) fn check_claim_with_ttl(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    ttl_ledgers: Option<u32>,
) -> Result<ClaimPlan, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    enforce_claim_limit(env, None)?;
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
        ttl_ledgers,
    })
}

/// Maximum persistent-entry TTL (in ledgers) the network allows. Read from
/// the host where available, otherwise the constant validated in tests.
pub fn max_entry_ttl_ledgers(env: &Env) -> u32 {
    let host_max = env.ledger().max_entry_ttl();
    if host_max == 0 {
        MAX_TTL_LEDGERS
    } else {
        host_max
    }
}

/// Validates a requested persistent-entry TTL against the network maximum.
/// `None` means "use the default horizon".
pub fn validate_ttl_ledgers(env: &Env, ttl_ledgers: Option<u32>) -> Result<Option<u32>, ContractError> {
    match ttl_ledgers {
        None => Ok(None),
        Some(0) => Err(ContractError::InvalidTtl),
        Some(ttl) if ttl > max_entry_ttl_ledgers(env) => Err(ContractError::InvalidTtl),
        Some(ttl) => Ok(Some(ttl)),
    }
}


/// Records a claim against the global and per-sponsor throughput counters.
/// Called from the write phase so a failed claim never consumes budget.
pub(crate) fn record_claim_limit(env: &Env, sponsor: Option<&Address>) {
    let Some(config) = storage::get_claim_limit_config(env) else {
        return;
    };
    if config.window_ledgers == 0 {
        return;
    }
    let window = config.window_ledgers;
    let window_id = Ledgers::now(env).0 / window;
    let ttl = window.saturating_add(1);
    if config.max_claims_per_window > 0 {
        storage::increment_claim_bucket(env, None, window_id, ttl);
    }
    if let Some(sponsor) = sponsor {
        if config.max_sponsor_claims_per_window > 0 {
            storage::increment_claim_bucket(env, Some(sponsor), window_id, ttl);
        }
    }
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
    // Covered by the payer's require_auth. Collect before touching storage so
    // a failing token leaves no state even without host rollback.
    let fee_paid = pricing::collect_fee(env, payer, &plan.fee);

    if let Some(current) = plan.release_current {
        storage::remove_folder(env, &current, owner);
    }
    if let Some(previous) = plan.release_previous {
        // Drops the previous owner's stale reverse mapping as well.
        storage::remove_folder(env, folder_name, &previous);
    }

    // Covered by the payer's require_auth. A failed transfer aborts the whole
    // invocation, so no name mapping is written.
    let fee_paid = pricing::collect_fee(env, payer, &plan.fee);

    record_claim_limit(env, None);
    storage::set_folder_owner(env, folder_name, owner);
    if let Some(expiry) = plan.expiry {
        let grace_secs = storage::get_lease_config(env)
            .map(|lease| lease.grace_secs)
            .unwrap_or(0);
        storage::set_folder_expiry(env, folder_name, expiry);
        storage::set_folder_lease(
            env,
            folder_name,
            &FolderLease { expiry, grace_secs },
        );
    }
    if let Some(ttl) = plan.ttl_ledgers {
        storage::extend_owner_ttl(env, owner, ttl);
    }
    events::folder_claimed(env, owner, folder_name, fee_paid);
    fee_paid
}

/// Extends every persistent entry keyed by `owner` to a custom TTL horizon
/// (in ledgers), bounded by the network maximum. TTL is a storage-rent
/// horizon, not ownership: it never changes who owns the name.
pub fn extend_owner_ttl_to(env: &Env, owner: &Address, ledgers: u32) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }
    let ttl = validate_ttl_ledgers(env, Some(ledgers))?.ok_or(ContractError::InvalidTtl)?;
    storage::extend_owner_ttl(env, owner, ttl);
    Ok(())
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
    apply_revoke(env, admin, folder_name, &owner, reason_code);
    Ok(())
}

/// Validation phase of a single revocation: checks the admin, the reason code
/// and that the name has an owner. Reads only; nothing is written.
pub(crate) fn check_revoke(
    env: &Env,
    admin: &Address,
    folder_name: &String,
    reason_code: u32,
) -> Result<Address, ContractError> {
    require_admin(env, admin)?;
    if reason_code == 0 || reason_code > MAX_REVOKE_REASON {
        return Err(ContractError::InvalidReasonCode);
    }
    storage::get_folder_owner(env, folder_name).ok_or(ContractError::FolderNotFound)
}

/// Write phase of a single revocation for an owner already resolved by
/// `check_revoke`. Infallible: every fallible value was checked beforehand.
/// Shared by the single-item `revoke_folder` and the bounded batch
/// `revoke_folders` entry point so both produce identical state and events.
pub(crate) fn apply_revoke(
    env: &Env,
    admin: &Address,
    folder_name: &String,
    owner: &Address,
    reason_code: u32,
) {
    // Cancel any in-flight recovery for the owner before its state is wiped,
    // so it can never execute and resurrect a half-deleted identity.
    let recovery_cancelled = crate::recovery::cancel_for_owner(env, owner);

    // Decrement the usage counter for the owner's template, if any.
    let template_decremented = if let Some(template_id) = storage::get_owner_template(env, owner) {
        storage::decrement_template_usage(env, &template_id);
        true
    } else {
        false
    };

    // Burn the portfolio token: drop the TokenOwner mapping without reusing
    // the token id (NextTokenId is left untouched).
    let token_burned = storage::remove_token_owner(env, owner);

    // Connections follow the identity: a revoked owner loses every edge.
    remove_all_connections(env, owner);

    // Delete every owner-scoped and name-scoped record.
    storage::remove_folder(env, folder_name, owner);
    storage::remove_owner_records(env, owner);
    storage::clear_portfolio_status(env, owner);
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
        events::port_burn(env, owner);
    }
    events::folder_revoked(
        env,
        admin,
        folder_name,
        owner,
        reason_code,
        recovery_cancelled,
        template_decremented,
        token_burned,
    );
}

// ── Mutual connections ────────────────────────────────────────────────────────

/// Canonical key for an undirected edge: `sha256(min_xdr || max_xdr)`.
fn connection_key(env: &Env, a: &Address, b: &Address) -> BytesN<32> {
    let (lo, hi) = if a.to_xdr(env) <= b.to_xdr(env) {
        (a, b)
    } else {
        (b, a)
    };
    let mut preimage = Bytes::new(env);
    preimage.append(&lo.to_xdr(env));
    preimage.append(&hi.to_xdr(env));
    env.crypto().sha256(&preimage).into()
}

/// Phase 1: `from` asks to connect with the owner of `to_name`. The pending
/// request lives in temporary storage and expires after
/// `CONNECTION_REQUEST_TTL_LEDGERS` ledgers. A new request from the same
/// sender replaces the previous one.
pub fn request_connection(
    env: &Env,
    from: &Address,
    to_name: &String,
    kind: &Symbol,
) -> Result<(), ContractError> {
    require_owner(env, from)?;
    require_not_blocked(env, &[from])?;
    let to = active_owner(env, to_name)?;
    if &to == from {
        return Err(ContractError::CannotConnectSelf);
    }
    if storage::get_connection(env, &connection_key(env, from, &to)).is_some() {
        return Err(ContractError::AlreadyConnected);
    }
    let now = Ledgers::now(env);
    storage::set_connection_request(
        env,
        from,
        &to,
        &ConnectionRequest {
            kind: kind.clone(),
            ledger: now.0,
        },
    );
    events::connection_requested(env, from, &to, kind);
    Ok(())
}

/// Phase 2: `to` accepts the pending request from `from`. Writes the edge and
/// bumps both owners' connection counters, enforcing the per-owner cap.
pub fn accept_connection(
    env: &Env,
    to: &Address,
    from_name: &String,
) -> Result<(), ContractError> {
    require_owner(env, to)?;
    require_not_blocked(env, &[to])?;
    let from = active_owner(env, from_name)?;
    if &from == to {
        return Err(ContractError::CannotConnectSelf);
    }
    let request = storage::get_connection_request(env, &from, to)
        .ok_or(ContractError::ConnectionRequestNotFound)?;
    let now = Ledgers::now(env);
    if now > Ledgers(request.ledger).saturating_add(Ledgers(crate::constants::CONNECTION_REQUEST_TTL_LEDGERS)) {
        storage::remove_connection_request(env, &from, to);
        return Err(ContractError::ConnectionRequestExpired);
    }
    let key = connection_key(env, &from, to);
    if storage::get_connection(env, &key).is_some() {
        storage::remove_connection_request(env, &from, to);
        return Err(ContractError::AlreadyConnected);
    }
    let from_count = storage::get_connection_count(env, &from);
    let to_count = storage::get_connection_count(env, to);
    if from_count >= MAX_CONNECTIONS_PER_OWNER || to_count >= MAX_CONNECTIONS_PER_OWNER {
        return Err(ContractError::ConnectionLimitReached);
    }
    storage::remove_connection_request(env, &from, to);
    storage::set_connection(
        env,
        &key,
        &Connection {
            a: from.clone(),
            b: to.clone(),
            kind: request.kind.clone(),
            since: now.0,
        },
    );
    storage::set_connection_count(env, &from, from_count + 1);
    storage::set_connection_count(env, to, to_count + 1);
    events::connection_accepted(env, &from, to, &request.kind);
    Ok(())
}

/// Removes the edge between `caller` and the owner of `other_name`. Either
/// side may remove it; the counters of both owners are decremented.
pub fn remove_connection(
    env: &Env,
    caller: &Address,
    other_name: &String,
) -> Result<(), ContractError> {
    require_owner(env, caller)?;
    let other = active_owner(env, other_name)?;
    let key = connection_key(env, caller, &other);
    let connection = storage::get_connection(env, &key).ok_or(ContractError::NotConnected)?;
    storage::remove_connection(env, &key);
    let caller_count = storage::get_connection_count(env, caller);
    if caller_count > 0 {
        storage::set_connection_count(env, caller, caller_count - 1);
    }
    let other_count = storage::get_connection_count(env, &other);
    if other_count > 0 {
        storage::set_connection_count(env, &other, other_count - 1);
    }
    events::connection_removed(env, caller, &other, &connection.kind);
    Ok(())
}

/// Whether `a` and `b` have a confirmed connection. The only on-chain read of
/// the graph; enumeration is the indexer's job.
pub fn is_connected(env: &Env, a: &Address, b: &Address) -> bool {
    storage::get_connection(env, &connection_key(env, a, b)).is_some()
}

/// Drops every connection of `owner` and decrements the counters of the
/// peers. Used by revocation and by recovery (which rekeys instead).
pub(crate) fn remove_all_connections(env: &Env, owner: &Address) {
    let keys = storage::get_connection_keys(env, owner);
    for key in keys.iter() {
        if let Some(connection) = storage::get_connection(env, &key) {
            let peer = if &connection.a == owner {
                connection.b.clone()
            } else {
                connection.a.clone()
            };
            storage::remove_connection(env, &key);
            let peer_count = storage::get_connection_count(env, &peer);
            if peer_count > 0 {
                storage::set_connection_count(env, &peer, peer_count - 1);
            }
            events::connection_removed(env, owner, &peer, &connection.kind);
        }
    }
    storage::set_connection_count(env, owner, 0);
}

/// Rekeys every connection of `old_owner` to `new_owner` after a recovery.
/// The edge key changes because it is derived from the owner addresses, so
/// each edge is removed under the old key and written under the new one.
pub(crate) fn rekey_connections(env: &Env, old_owner: &Address, new_owner: &Address) {
    let keys = storage::get_connection_keys(env, old_owner);
    for key in keys.iter() {
        if let Some(connection) = storage::get_connection(env, &key) {
            let peer = if &connection.a == old_owner {
                connection.b.clone()
            } else {
                connection.a.clone()
            };
            storage::remove_connection(env, &key);
            let new_key = connection_key(env, new_owner, &peer);
            storage::set_connection(
                env,
                &new_key,
                &Connection {
                    a: new_owner.clone(),
                    b: peer,
                    kind: connection.kind,
                    since: connection.since,
                },
            );
        }
    }
    let count = storage::get_connection_count(env, old_owner);
    storage::set_connection_count(env, old_owner, 0);
    storage::set_connection_count(env, new_owner, count);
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
    if storage::records_use_single_map(env) {
        // Single bounded map: one entry holds every key/value pair, so the
        // whole map is rewritten on each set. `MAX_RECORDS` still bounds it.
        let mut records = storage::get_records_map(env, &folder_name);
        if !records.contains_key(key.clone()) && records.len() >= crate::constants::MAX_RECORDS {
            return Err(ContractError::RecordLimitReached);
        }
        records.set(key.clone(), value.clone());
        storage::set_records_map(env, &folder_name, &records);
    } else {
        let mut keys = storage::get_record_keys(env, &folder_name);
        if !keys.contains(key) {
            if keys.len() >= crate::constants::MAX_RECORDS {
                return Err(ContractError::RecordLimitReached);
            }
            keys.push_back(key.clone());
            storage::set_record_keys(env, &folder_name, &keys);
        }
        storage::set_record(env, &folder_name, key, value);
    }
    events::record_set(env, owner, &folder_name, key, value);
    Ok(())
}

pub fn remove_record(env: &Env, owner: &Address, key: &Symbol) -> Result<(), ContractError> {
    let folder_name = owned_folder(env, owner)?;
    if storage::records_use_single_map(env) {
        let mut records = storage::get_records_map(env, &folder_name);
        if !records.contains_key(key.clone()) {
            return Err(ContractError::RecordNotFound);
        }
        records.remove(key.clone());
        storage::set_records_map(env, &folder_name, &records);
    } else {
        let mut keys = storage::get_record_keys(env, &folder_name);
        let index = keys
            .first_index_of(key)
            .ok_or(ContractError::RecordNotFound)?;
        keys.remove(index);
        storage::set_record_keys(env, &folder_name, &keys);
        storage::remove_record(env, &folder_name, key);
    }
    events::record_removed(env, owner, &folder_name, key);
    Ok(())
}

pub fn get_record(env: &Env, folder_name: &String, key: &Symbol) -> Result<String, ContractError> {
    get_folder(env, folder_name)?;
    if storage::records_use_single_map(env) {
        storage::get_records_map(env, folder_name)
            .get(key.clone())
            .ok_or(ContractError::RecordNotFound)
    } else {
        storage::get_record(env, folder_name, key).ok_or(ContractError::RecordNotFound)
    }
}

/// Lists the keys of every text record set on `folder_name`.
pub fn get_record_keys(env: &Env, folder_name: &String) -> Result<Vec<Symbol>, ContractError> {
    get_folder(env, folder_name)?;
    if storage::records_use_single_map(env) {
        let records = storage::get_records_map(env, folder_name);
        let mut keys = Vec::new(env);
        for (key, _) in records.iter() {
            keys.push_back(key);
        }
        Ok(keys)
    } else {
        Ok(storage::get_record_keys(env, folder_name))
    }
}

pub fn get_records(env: &Env, folder_name: &String) -> Result<Map<Symbol, String>, ContractError> {
    get_folder(env, folder_name)?;
    if storage::records_use_single_map(env) {
        // One storage read for the whole map.
        return Ok(storage::get_records_map(env, folder_name));
    }
    let mut records = Map::new(env);
    for key in storage::get_record_keys(env, folder_name).iter() {
        if let Some(value) = storage::get_record(env, folder_name, &key) {
            records.set(key, value);
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::LeaseConfig;
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::token::{StellarAssetClient, TokenClient};

    const PERIOD: u64 = 1_000;
    const GRACE: u64 = 100;

    struct Harness<'a> {
        env: &'a Env,
        contract: Address,
        token: Address,
        treasury: Address,
        admin: Address,
    }

    fn setup(env: &Env) -> Harness<'_> {
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let admin = Address::generate(env);
        let treasury = Address::generate(env);
        let token = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let h = Harness {
            env,
            contract,
            token,
            treasury,
            admin,
        };
        env.as_contract(&h.contract, || {
            storage::set_lease_config(
                env,
                &LeaseConfig {
                    period_secs: PERIOD,
                    grace_secs: GRACE,
                },
            );
        });
        h
    }

    impl Harness<'_> {
        fn set_fee(&self, amount: i128) {
            let env = self.env;
            env.as_contract(&self.contract, || {
                storage::set_claim_fee(
                    env,
                    &crate::types::ClaimFee {
                        token: self.token.clone(),
                        treasury: self.treasury.clone(),
                        amount,
                    },
                );
            });
        }

        fn mint(&self, to: &Address, amount: i128) {
            StellarAssetClient::new(self.env, &self.token).mint(to, &amount);
        }

        fn balance(&self, who: &Address) -> i128 {
            TokenClient::new(self.env, &self.token).balance(who)
        }

        fn claim(&self, owner: &Address, name: &String) -> Result<i128, ContractError> {
            let env = self.env;
            env.as_contract(&self.contract, || {
                let plan = check_claim(env, owner, name)?;
                Ok(apply_claim(env, owner, owner, name, plan))
            })
        }

        fn claim_with_ttl(
            &self,
            owner: &Address,
            name: &String,
            ttl_ledgers: Option<u32>,
        ) -> Result<i128, ContractError> {
            let env = self.env;
            env.as_contract(&self.contract, || {
                let plan = check_claim_with_ttl(env, owner, name, ttl_ledgers)?;
                Ok(apply_claim(env, owner, owner, name, plan))
            })
        }

        fn owner_of(&self, name: &String) -> Option<Address> {
            let env = self.env;
            env.as_contract(&self.contract, || storage::get_folder_owner(env, name))
        }

        fn name_of(&self, owner: &Address) -> Option<String> {
            let env = self.env;
            env.as_contract(&self.contract, || storage::get_owner_folder(env, owner))
        }

        fn expiry_of(&self, name: &String) -> Option<u64> {
            let env = self.env;
            env.as_contract(&self.contract, || storage::get_folder_expiry(env, name))
        }

        fn set_expiry(&self, name: &String, expiry: u64) {
            let env = self.env;
            env.as_contract(&self.contract, || {
                storage::set_folder_expiry(env, name, expiry)
            });
        }
    }

    fn name(env: &Env, s: &str) -> String {
        String::from_str(env, s)
    }

    #[test]
    fn no_fee_charges_nothing() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(0));
        assert_eq!(h.owner_of(&n), Some(owner.clone()));
        assert_eq!(h.name_of(&owner), Some(n));
    }

    #[test]
    fn flat_fee_is_transferred_and_reported() {
        let env = Env::default();
        let h = setup(&env);
        h.set_fee(250);
        let owner = Address::generate(&env);
        h.mint(&owner, 1_000);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(250));
        assert_eq!(h.balance(&owner), 750);
        assert_eq!(h.balance(&h.treasury), 250);
    }

    #[test]
    fn treasury_is_contract_itself() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        h.mint(&owner, 1_000);
        let env_ref = &env;
        env_ref.as_contract(&h.contract, || {
            storage::set_claim_fee(
                env_ref,
                &crate::types::ClaimFee {
                    token: h.token.clone(),
                    treasury: h.contract.clone(),
                    amount: 100,
                },
            );
        });
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(100));
        assert_eq!(h.balance(&owner), 900);
        assert_eq!(h.balance(&h.contract), 100);
    }

    #[test]
    fn insufficient_balance_leaves_no_mapping() {
        let env = Env::default();
        let h = setup(&env);
        h.set_fee(500);
        let owner = Address::generate(&env);
        h.mint(&owner, 100);
        let n = name(&env, "alice");
        let result = env.as_contract(&h.contract, || {
            let plan = check_claim(&env, &owner, &n)?;
            Ok::<i128, ContractError>(apply_claim(&env, &owner, &owner, &n, plan))
        });
        assert!(result.is_err());
        assert_eq!(h.owner_of(&n), None);
        assert_eq!(h.name_of(&owner), None);
    }

    #[test]
    fn expiry_written_matches_plan() {
        let env = Env::default();
        let h = setup(&env);
        env.ledger().set_timestamp(5_000);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        let planned = env.as_contract(&h.contract, || {
            check_claim(&env, &owner, &n).map(|p| p.expiry)
        });
        assert_eq!(planned, Ok(Some(5_000 + PERIOD)));
        assert_eq!(h.claim(&owner, &n), Ok(0));
        assert_eq!(h.expiry_of(&n), Some(5_000 + PERIOD));
    }

    #[test]
    fn lease_state_table_controls_claim() {
        let env = Env::default();
        let h = setup(&env);
        let now = 10_000;
        env.ledger().set_timestamp(now);

        // (state, expiry, expected result for target name)
        let cases: [(u64, bool); 4] = [
            (now + PERIOD, false),   // Active
            (now - 1, false),        // Grace
            (now - GRACE - 1, true), // Released
            (now - GRACE - 1, true), // Released again, fresh owner
        ];
        for (i, (expiry, should_succeed)) in cases.iter().enumerate() {
            let previous = Address::generate(&env);
            let claimant = Address::generate(&env);
            let n = name(&env, "target");
            env.as_contract(&h.contract, || {
                storage::set_folder_owner(&env, &n, &previous);
                storage::set_owner_folder(&env, &previous, &n);
                storage::set_folder_expiry(&env, &n, *expiry);
            });
            let result = h.claim(&claimant, &n);
            if *should_succeed {
                assert!(result.is_ok(), "case {i} should succeed");
                assert_eq!(h.owner_of(&n), Some(claimant.clone()));
                assert_eq!(h.name_of(&claimant), Some(n.clone()));
                assert_eq!(h.name_of(&previous), None);
            } else {
                assert!(result.is_err(), "case {i} should fail");
                assert_eq!(h.owner_of(&n), Some(previous.clone()));
                assert_eq!(h.name_of(&claimant), None);
            }
            // Reset for the next case.
            env.as_contract(&h.contract, || {
                storage::remove_folder(&env, &n, &previous);
                storage::remove_owner_folder(&env, &previous);
            });
        }
    }

    #[test]
    fn released_own_name_is_dropped_on_new_claim() {
        let env = Env::default();
        let h = setup(&env);
        let now = 20_000;
        env.ledger().set_timestamp(now);
        let owner = Address::generate(&env);
        let old = name(&env, "oldname");
        let new = name(&env, "newname");
        env.as_contract(&h.contract, || {
            storage::set_folder_owner(&env, &old, &owner);
            storage::set_owner_folder(&env, &owner, &old);
            storage::set_folder_expiry(&env, &old, now - GRACE - 1);
        });
        assert_eq!(h.claim(&owner, &new), Ok(0));
        assert_eq!(h.owner_of(&old), None);
        assert_eq!(h.owner_of(&new), Some(owner.clone()));
        assert_eq!(h.name_of(&owner), Some(new));
    }

    #[test]
    fn renew_reports_receipt_amount() {
        let env = Env::default();
        let h = setup(&env);
        h.set_fee(100);
        let owner = Address::generate(&env);
        h.mint(&owner, 1_000);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(100));
        let new_expiry = env.as_contract(&h.contract, || renew_folder(&env, &owner, 2));
        assert!(new_expiry.is_ok());
        assert_eq!(h.balance(&owner), 700);
        assert_eq!(h.balance(&h.treasury), 300);
    }

    #[test]
    fn custom_ttl_is_bounded_by_network_max() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        let max = max_entry_ttl_ledgers(&env);
        assert!(h.claim_with_ttl(&owner, &n, Some(max + 1)).is_err());
        assert!(h.claim_with_ttl(&owner, &n, Some(0)).is_err());
        assert_eq!(h.owner_of(&n), None);
        assert_eq!(h.claim_with_ttl(&owner, &n, Some(max)), Ok(0));
        assert_eq!(h.owner_of(&n), Some(owner.clone()));
    }

    #[test]
    fn extend_owner_ttl_to_rejects_out_of_range() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(0));
        let max = max_entry_ttl_ledgers(&env);
        let too_big = env.as_contract(&h.contract, || extend_owner_ttl_to(&env, &owner, max + 1));
        assert!(too_big.is_err());
        let zero = env.as_contract(&h.contract, || extend_owner_ttl_to(&env, &owner, 0));
        assert!(zero.is_err());
        let ok = env.as_contract(&h.contract, || extend_owner_ttl_to(&env, &owner, max));
        assert_eq!(ok, Ok(()));
    }


    fn connect(h: &Harness<'_>, from: &Address, to_name: &String, kind: &Symbol) {
        let env = h.env;
        env.as_contract(&h.contract, || {
            request_connection(env, from, to_name, kind).unwrap();
        });
    }

    fn accept(h: &Harness<'_>, to: &Address, from_name: &String) {
        let env = h.env;
        env.as_contract(&h.contract, || {
            accept_connection(env, to, from_name).unwrap();
        });
    }

    fn connected(h: &Harness<'_>, a: &Address, b: &Address) -> bool {
        let env = h.env;
        env.as_contract(&h.contract, || is_connected(env, a, b))
    }

    #[test]
    fn connection_request_expires() {
        let env = Env::default();
        let h = setup(&env);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let alice_name = name(&env, "alice");
        let bob_name = name(&env, "bob");
        assert_eq!(h.claim(&alice, &alice_name), Ok(0));
        assert_eq!(h.claim(&bob, &bob_name), Ok(0));
        let kind = Symbol::new(&env, "worked_with");
        connect(&h, &alice, &bob_name, &kind);
        env.ledger().set_sequence_number(
            crate::constants::CONNECTION_REQUEST_TTL_LEDGERS + 1,
        );
        let result = env.as_contract(&h.contract, || {
            accept_connection(&env, &bob, &alice_name)
        });
        assert_eq!(result, Err(ContractError::ConnectionRequestExpired));
        assert!(!connected(&h, &alice, &bob));
    }

    #[test]
    fn connection_cap_is_enforced() {
        let env = Env::default();
        let h = setup(&env);
        let hub = Address::generate(&env);
        let hub_name = name(&env, "hub");
        assert_eq!(h.claim(&hub, &hub_name), Ok(0));
        let kind = Symbol::new(&env, "worked_with");
        for i in 0..MAX_CONNECTIONS_PER_OWNER {
            let peer = Address::generate(&env);
            let peer_name = String::from_str(&env, &format!("peer{i}"));
            assert_eq!(h.claim(&peer, &peer_name), Ok(0));
            connect(&h, &peer, &hub_name, &kind);
            accept(&h, &hub, &peer_name);
        }
        let extra = Address::generate(&env);
        let extra_name = name(&env, "extra");
        assert_eq!(h.claim(&extra, &extra_name), Ok(0));
        connect(&h, &extra, &hub_name, &kind);
        let result = env.as_contract(&h.contract, || {
            accept_connection(&env, &hub, &extra_name)
        });
        assert_eq!(result, Err(ContractError::ConnectionLimitReached));
        assert!(!connected(&h, &hub, &extra));
    }

    #[test]
    fn connection_removed_by_either_side() {
        let env = Env::default();
        let h = setup(&env);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let alice_name = name(&env, "alice");
        let bob_name = name(&env, "bob");
        assert_eq!(h.claim(&alice, &alice_name), Ok(0));
        assert_eq!(h.claim(&bob, &bob_name), Ok(0));
        let kind = Symbol::new(&env, "worked_with");
        connect(&h, &alice, &bob_name, &kind);
        accept(&h, &bob, &alice_name);
        assert!(connected(&h, &alice, &bob));
        env.as_contract(&h.contract, || {
            remove_connection(&env, &bob, &alice_name).unwrap();
        });
        assert!(!connected(&h, &alice, &bob));
        // Re-establish and remove from the other side.
        connect(&h, &alice, &bob_name, &kind);
        accept(&h, &bob, &alice_name);
        env.as_contract(&h.contract, || {
            remove_connection(&env, &alice, &bob_name).unwrap();
        });
        assert!(!connected(&h, &alice, &bob));
    }

    #[test]
    fn connections_follow_recovery_and_are_removed_on_revoke() {
        let env = Env::default();
        let h = setup(&env);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let alice_name = name(&env, "alice");
        let bob_name = name(&env, "bob");
        assert_eq!(h.claim(&alice, &alice_name), Ok(0));
        assert_eq!(h.claim(&bob, &bob_name), Ok(0));
        let kind = Symbol::new(&env, "worked_with");
        connect(&h, &alice, &bob_name, &kind);
        accept(&h, &bob, &alice_name);
        assert!(connected(&h, &alice, &bob));

        // Recovery rekeys the edge to the new owner.
        let recovered = Address::generate(&env);
        env.as_contract(&h.contract, || {
            rekey_connections(&env, &alice, &recovered);
        });
        assert!(!connected(&h, &alice, &bob));
        assert!(connected(&h, &recovered, &bob));

        // Revocation drops every edge of the revoked owner.
        env.as_contract(&h.contract, || {
            remove_all_connections(&env, &recovered);
        });
        assert!(!connected(&h, &recovered, &bob));
    }


    // ── Worst-case resource budgets ───────────────────────────────────────────

    /// Network limits from the Stellar protocol (Soroban resource limits).
    const NETWORK_CPU_INSNS: u64 = 100_000_000;
    const NETWORK_MEM_BYTES: u64 = 40 * 1024 * 1024;
    const NETWORK_READ_ENTRIES: u64 = 40;
    const NETWORK_READ_BYTES: u64 = 200_000;
    /// Required headroom: measured cost must be at most 70% of the limit.
    const MARGIN_NUM: u64 = 7;
    const MARGIN_DEN: u64 = 10;

    fn assert_budget(label: &str, measured: u64, limit: u64) {
        let allowed = limit / MARGIN_DEN * MARGIN_NUM;
        assert!(
            measured <= allowed,
            "{label}: measured {measured} exceeds 70% of limit {limit} (allowed {allowed})"
        );
    }

    fn fill_records(env: &Env, contract: &Address, folder_name: &String) {
        env.as_contract(contract, || {
            let mut keys = soroban_sdk::Vec::new(env);
            for i in 0..MAX_RECORDS {
                let key = Symbol::new(env, &format!("k{i}"));
                let value = String::from_str(env, "v");
                keys.push_back(key.clone());
                storage::set_record(env, folder_name, &key, &value);
            }
            storage::set_record_keys(env, folder_name, &keys);
        });
    }

    #[test]
    fn get_records_budget_at_max_fill() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(0));
        fill_records(&env, &h.contract, &n);

        env.as_contract(&h.contract, || {
            env.cost_estimate().budget().reset_unlimited();
            let records = get_records(&env, &n).unwrap();
            assert_eq!(records.len(), MAX_RECORDS);
            let budget = env.cost_estimate().budget();
            assert_budget("get_records cpu", budget.cpu_instruction_cost(), NETWORK_CPU_INSNS);
            assert_budget("get_records mem", budget.memory_bytes_cost(), NETWORK_MEM_BYTES);
            assert_budget(
                "get_records read entries",
                budget.read_entries() as u64,
                NETWORK_READ_ENTRIES,
            );
            assert_budget(
                "get_records read bytes",
                budget.read_bytes() as u64,
                NETWORK_READ_BYTES,
            );
        });
    }

    #[test]
    fn get_records_budget_cross_contract() {
        let env = Env::default();
        let h = setup(&env);
        let owner = Address::generate(&env);
        let n = name(&env, "alice");
        assert_eq!(h.claim(&owner, &n), Ok(0));
        fill_records(&env, &h.contract, &n);

        // Deploy the folder-pay example and invoke get_records through it so
        // the measurement includes the cross-contract instantiation cost.
        let caller = env.register(folder_pay::FolderPayContract, ());
        env.as_contract(&caller, || {
            env.cost_estimate().budget().reset_unlimited();
            let records = folder_pay::read_records(&env, &h.contract, &n);
            assert_eq!(records.len(), MAX_RECORDS);
            let budget = env.cost_estimate().budget();
            assert_budget(
                "get_records cross-contract cpu",
                budget.cpu_instruction_cost(),
                NETWORK_CPU_INSNS,
            );
            assert_budget(
                "get_records cross-contract mem",
                budget.memory_bytes_cost(),
                NETWORK_MEM_BYTES,
            );
            assert_budget(
                "get_records cross-contract read entries",
                budget.read_entries() as u64,
                NETWORK_READ_ENTRIES,
            );
            assert_budget(
                "get_records cross-contract read bytes",
                budget.read_bytes() as u64,
                NETWORK_READ_BYTES,
            );
        });
    }


    #[test]
    fn contract_sponsor_pays_sponsored_claim() {
        let env = Env::default();
        let h = setup(&env);
        h.set_fee(250);
        let sponsor = env.register(crate::test_smart_wallet::SmartWallet, ());
        let owner = Address::generate(&env);
        h.mint(&sponsor, 1_000);
        let n = name(&env, "alice");
        let deadline = env.ledger().sequence() + 100;
        let result = env.as_contract(&h.contract, || {
            sponsored_claim(&env, &sponsor, &owner, &n, 250, deadline)
        });
        assert_eq!(result, Ok(()));
        assert_eq!(h.owner_of(&n), Some(owner.clone()));
        assert_eq!(h.name_of(&owner), Some(n));
        assert_eq!(h.balance(&sponsor), 750);
        assert_eq!(h.balance(&h.treasury), 250);
    }
}
