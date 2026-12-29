#![no_std]
// Contract code must fail with typed `ContractError`s, never panic (#238).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects
    )
)]

mod access_control;
mod constants;
mod economics;
mod errors;
mod events;
mod identity_map;
mod nft_mint;
mod pricing;
mod recovery;
mod royalties;
mod storage;
mod template_registry;
mod time;
mod types;
mod validation;

#[cfg(test)]
mod test;
#[cfg(test)]
mod test_adversarial_tokens;
#[cfg(test)]
mod test_utils;

#[cfg(feature = "lib")]
pub use crate::types::DataKey;

use soroban_sdk::{
    contract, contractimpl, symbol_short, Address, Bytes, BytesN, ContractExecutable, Env, String,
    Vec,
};

use crate::errors::ContractError;
use crate::time::{Ledgers, Seconds};
use crate::types::{
    AdminChange, AdminLogEntry, AdminOp, AdminSubject, CidEntry, ClaimFee, ClaimLimits, SignedUpdate, ClaimQuote, MintQuote, UpdateQuote, ImportRecord, TemplateMeta, Feature, GuardianConfig, LeaseConfig, Limits,
    PaymentAddress, PortfolioNFT, PortfolioStatus, PortfolioVisibility, PriceTiers, PricingUnit,
    Recovery, RecoveryRequest, Revocation, Template, TemplatePrice, TextRecord,
};

#[contract]
pub struct FolderContract;

/// Guards state-changing entry points: fails before initialization and keeps
/// the contract instance alive afterwards.
///
/// The instance TTL is only extended when it has fallen below
/// `INSTANCE_LIFETIME_THRESHOLD`, so a call whose instance TTL is already
/// sufficient performs no write to the shared instance entry. That keeps
/// otherwise independent user writes (e.g. `mint_portfolio`) free of a
/// shared-key write and therefore parallelisable.
fn require_initialized(env: &Env) -> Result<(), ContractError> {
    if !storage::is_initialized(env) {
        return Err(ContractError::NotInitialized);
    }
    if env
        .storage()
        .instance()
        .get_ttl()
        < constants::INSTANCE_LIFETIME_THRESHOLD
    {
        storage::extend_instance(env);
    }
    Ok(())
}

/// Fails with `FeaturePaused` when the circuit breaker for `feature` is open.
/// Never call this from an exit path (reads, `cancel_recovery`,
/// `claim_royalties`, `extend_*_ttl`): those must stay available while every
/// breaker is open.
fn require_feature_enabled(env: &Env, feature: Feature) -> Result<(), ContractError> {
    if storage::is_feature_paused(env, feature) {
        return Err(ContractError::FeaturePaused);
    }
    Ok(())
}

/// Shared validation for the bounded moderation batches (#358): the batch must
/// be non-empty and at most `MAX_MODERATION_BATCH` items. Every item is
/// validated before the first write so a batch is all-or-nothing.
fn validate_moderation_batch_len(len: u32) -> Result<(), ContractError> {
    if len == 0 || len > constants::MAX_MODERATION_BATCH {
        return Err(ContractError::InvalidBatchSize);
    }
    Ok(())
}

fn string_to_symbol(env: &Env, key: &String) -> Symbol {
    let bytes = key.to_bytes();
    let mut buf = [0u8; 16];
    let mut len = 0usize;
    for byte in bytes.iter() {
        if let Some(slot) = buf.get_mut(len) {
            *slot = byte;
            len = len.saturating_add(1);
        }
    }
    match core::str::from_utf8(buf.get(..len).unwrap_or(&[])) {
        Ok(text) => Symbol::new(env, text),
        Err(_) => Symbol::new(env, "invalid"),
    }
}

#[contractimpl]
impl FolderContract {
    // ── Admin ─────────────────────────────────────────────────────────────────

    pub fn initialize(env: Env, admin: Address) -> Result<(), ContractError> {
        admin.require_auth();
        if storage::is_initialized(&env) {
            return Err(ContractError::AlreadyInitialized);
        }
        let mut admins = soroban_sdk::Vec::new(&env);
        admins.push_back(admin.clone());
        storage::save_admins(&env, &admins);
        storage::set_initialized(&env);
        storage::extend_instance(&env);
        storage::append_admin_log(
            &env,
            &admin,
            symbol_short!("init"),
            AdminSubject::Address(admin.clone()),
        );
        events::contract_initialized(&env, &admin);
        Ok(())
    }

    /// Returns the current admin list (empty before initialization).
    pub fn get_admins(env: Env) -> Vec<Address> {
        storage::get_admins(&env)
    }

    pub fn add_admin(
        env: Env,
        admin: Address,
        new_admin: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::add_admin(&env, &admin, &new_admin)
    }

    pub fn remove_admin(
        env: Env,
        admin: Address,
        target: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::remove_admin(&env, &admin, &target)
    }

    /// Queues an admin change (add/remove admin, or a wasm upgrade) for
    /// execution after its timelock: `ADMIN_TIMELOCK_LEDGERS` for admin set
    /// changes, `UPGRADE_TIMELOCK_LEDGERS` for upgrades. Emits `adm_q` with
    /// the operation and, for upgrades, the proposed wasm hash.
    pub fn queue_admin_change(
        env: Env,
        admin: Address,
        op: AdminOp,
        target: Address,
    ) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        access_control::queue_admin_change(&env, &admin, op, &target)
    }

    /// Records an admin's approval of a queued admin change. The proposer's
    /// queueing counts as the first approval; approvals from admins who have
    /// since been removed no longer count. Emits `adm_ap [admin, op_id,
    /// approvals]`.
    pub fn approve_admin_change(
        env: Env,
        admin: Address,
        op_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::approve_admin_change(&env, &admin, op_id)
    }

    /// Executes a queued admin change once its ETA ledger has passed and at
    /// least `admin_quorum` current admins have approved it. This is the only
    /// path that mutates the admin set or the contract code.
    pub fn execute_admin_change(env: Env, admin: Address, op_id: u32) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::execute_admin_change(&env, &admin, op_id)
    }

    /// Cancels a queued admin change before it is executed.
    pub fn cancel_admin_change(env: Env, admin: Address, op_id: u32) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::cancel_admin_change(&env, &admin, op_id)
    }

    /// Returns the bounded queue of timelocked admin changes. Operators use
    /// this view to inspect ETA and operation IDs before collecting signatures.
    pub fn get_pending_admin_changes(env: Env) -> Vec<(u32, AdminChange)> {
        storage::get_pending_admin_changes(&env)
    }


    /// Opens or closes the per-feature circuit breakers (#360).
    ///
    /// Pausing is immediate and may be done by any admin. Unpausing is
    /// asymmetric: it is queued behind the admin timelock and applied by
    /// `execute_admin_change`, so a compromised admin key cannot silently
    /// re-enable a feature. Exit paths (reads, `cancel_recovery`,
    /// `claim_royalties`, `extend_*_ttl`) are never pausable.
    pub fn set_paused(
        env: Env,
        admin: Address,
        features: Feature,
        paused: bool,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        if paused {
            storage::set_features_paused(&env, features);
            events::feature_paused(&env, &admin, features, true);
            storage::append_admin_log(
                &env,
                &admin,
                symbol_short!("pause"),
                AdminSubject::Address(admin.clone()),
            );
            Ok(())
        } else {
            access_control::queue_unpause(&env, &admin, features)
        }
    }

    /// Returns the bitmask of currently paused features.
    pub fn get_paused_features(env: Env) -> Feature {
        storage::get_features_paused(&env)
    }

    pub fn block_address(
        env: Env,
        admin: Address,
        addr: Address,
        reason_code: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        if storage::is_admin(&env, &addr) {
            return Err(ContractError::CannotBlockAdmin);
        }
        storage::block_address(&env, &addr);
        events::address_blocked(&env, &admin, &addr, reason_code);
        Ok(())
    }

    /// Blocks up to `MAX_MODERATION_BATCH` addresses atomically (#358).
    ///
    /// All-or-nothing: the batch length is checked and every item is validated
    /// (no admin may be blocked) before the first write, so a failing item
    /// leaves no partial state. An address that is already blocked is a no-op
    /// item: it does not fail the batch and emits no per-item event. Emits one
    /// `address_blocked` event per newly blocked address plus a single
    /// `mod_batch` summary event, and records one admin log entry for the
    /// batch.
    pub fn block_addresses(
        env: Env,
        admin: Address,
        items: Vec<(Address, u32)>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        validate_moderation_batch_len(items.len())?;
        for item in items.iter() {
            let (addr, _) = item;
            if storage::is_admin(&env, &addr) {
                return Err(ContractError::CannotBlockAdmin);
            }
        }
        let mut applied: u32 = 0;
        for item in items.iter() {
            let (addr, reason_code) = item;
            if storage::is_blocked(&env, &addr) {
                continue;
            }
            storage::block_address(&env, &addr);
            events::address_blocked(&env, &admin, &addr, reason_code);
            applied = applied.saturating_add(1);
        }
        events::moderation_batch(&env, &admin, symbol_short!("block"), applied);
        storage::append_admin_log(
            &env,
            &admin,
            symbol_short!("blk_b"),
            AdminSubject::Address(admin.clone()),
        );
        Ok(())
    }

    pub fn unblock_address(
        env: Env,
        admin: Address,
        addr: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        storage::unblock_address(&env, &addr);
        events::address_unblocked(&env, &admin, &addr);
        Ok(())
    }

    pub fn is_blocked(env: Env, addr: Address) -> bool {
        storage::is_blocked(&env, &addr)
    }

    /// Returns `true` when `addr` is blocked. Central moderation check used by
    /// every role entry point through `access_control::require_not_blocked`.
    pub fn is_address_blocked(env: Env, addr: Address) -> bool {
        access_control::require_not_blocked(&env, &[&addr]).is_err()
    }

    /// Sets the moderation status of an existing portfolio. Fails with
    /// `PortfolioNotFound` if `owner` has no portfolio. `Visible` clears any
    /// flag; `Flagged` and `Hidden` are recorded in the admin log.
    pub fn set_portfolio_flag(
        env: Env,
        admin: Address,
        owner: Address,
        status: PortfolioStatus,
        reason_code: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::set_portfolio_status(&env, &admin, &owner, status, reason_code)
    }

    /// Sets the moderation status of up to `MAX_MODERATION_BATCH` portfolios
    /// atomically (#358).
    ///
    /// All-or-nothing: the batch length is checked and every owner must have a
    /// portfolio before the first write, so a missing portfolio leaves no
    /// partial state. An item whose status already equals the requested status
    /// is a no-op: it does not fail the batch and emits no per-item event.
    /// Emits one `pf_flag` event per changed portfolio plus a single `mod_batch`
    /// summary event, and records one admin log entry for the batch.
    pub fn flag_portfolios(
        env: Env,
        admin: Address,
        items: Vec<(Address, PortfolioStatus, u32)>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        validate_moderation_batch_len(items.len())?;
        for item in items.iter() {
            let (owner, _, _) = item;
            if storage::get_portfolio(&env, &owner).is_none() {
                return Err(ContractError::PortfolioNotFound);
            }
        }
        let mut applied: u32 = 0;
        for item in items.iter() {
            let (owner, status, reason_code) = item;
            if storage::get_portfolio_status(&env, &owner) == status {
                continue;
            }
            nft_mint::set_portfolio_status(&env, &admin, &owner, status, reason_code)?;
            applied = applied.saturating_add(1);
        }
        events::moderation_batch(&env, &admin, symbol_short!("flag"), applied);
        storage::append_admin_log(
            &env,
            &admin,
            symbol_short!("flg_b"),
            AdminSubject::Address(admin.clone()),
        );
        Ok(())
    }

    /// Legacy numeric view of the portfolio status: 0 = Visible, 1 = Flagged,
    /// 2 = Hidden. Prefer `get_portfolio_status`.
    pub fn get_portfolio_flag(env: Env, owner: Address) -> u32 {
        storage::get_portfolio_flag(&env, &owner)
    }

    /// Returns the most recent admin actions, oldest first, capped at
    /// `MAX_ADMIN_LOG_ENTRIES`.
    pub fn get_admin_log(env: Env) -> Vec<AdminLogEntry> {
        storage::get_admin_log(&env)
    }

    /// Typed moderation status of `owner`'s portfolio (`Visible` when unset).
    pub fn get_portfolio_status(env: Env, owner: Address) -> PortfolioStatus {
        storage::get_portfolio_status(&env, &owner)
    }

    // ── Economics ─────────────────────────────────────────────────────────────

    /// Sets the Folder claim fee. An `amount` of 0 disables the fee.
    pub fn set_claim_fee(
        env: Env,
        admin: Address,
        token: Address,
        amount: i128,
        treasury: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        economics::set_claim_fee(&env, &admin, &token, amount, &treasury)
    }

    /// Replaces the length-based premium tiers (at most `MAX_PRICE_TIERS`,
    /// sorted, validated). Tiers only apply while a claim fee is configured;
    /// labels longer than every tier pay the `ClaimFee` amount.
    pub fn set_price_tiers(
        env: Env,
        admin: Address,
        tiers: PriceTiers,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        pricing::set_price_tiers(&env, &admin, &tiers)
    }

    /// Returns the current length-based premium tiers.
    pub fn get_price_tiers(env: Env) -> PriceTiers {
        storage::get_price_tiers(&env)
    }

    /// Fee charged to claim `folder_name` (or to renew it for one period).
    /// Labels longer than every configured tier pay the `ClaimFee` amount.
    pub fn quote_claim(env: Env, folder_name: String) -> Result<i128, ContractError> {
        pricing::quote_claim(&env, &folder_name).map(|quote| quote.amount)
    }

    /// Configures the pricing unit. `PricingUnit::Usd` prices claims in USD
    /// through a SEP-40 oracle (`lastprice`, `decimals`), rejecting stale or
    /// deviating quotes; `PricingUnit::Fixed` restores the fixed-token mode.
    pub fn set_pricing_unit(
        env: Env,
        admin: Address,
        unit: PricingUnit,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        pricing::set_pricing_unit(&env, &admin, &unit)
    }

    /// Returns the configured pricing unit, if any.
    pub fn get_pricing_unit(env: Env) -> Option<PricingUnit> {
        storage::get_pricing_unit(&env)
    }

    /// Adds or updates an allowlisted payment token and its decimals. Admin
    /// only.
    pub fn set_payment_token(
        env: Env,
        admin: Address,
        token: Address,
        decimals: u32,
        allowed: bool,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        pricing::set_payment_token(&env, &admin, &token, decimals, allowed)
    }

    /// Quotes the claim fee for `folder_name` in `token`, converting the
    /// reference price through the SEP-40 oracle. Fails with
    /// `TokenNotAllowed` when `token` is not allowlisted, and with the oracle
    /// errors when the price is stale, deviating or zero.
    pub fn quote_claim_in(
        env: Env,
        folder_name: String,
        token: Address,
    ) -> Result<i128, ContractError> {
        pricing::quote_claim_in(&env, &folder_name, &token)
    }

    // ── Leases ────────────────────────────────────────────────────────────────

    /// Enables leases of `period_days` with a `grace_days` grace period for
    /// new claims. `period_days == 0` restores permanent mode (the default).
    /// Both delays are wall-clock: stored and compared in seconds.
    ///
    /// Bounded: when leases are enabled, `period_days` must be at least
    /// `MIN_LEASE_PERIOD_DAYS` and `grace_days` must lie within
    /// `[MIN_GRACE_DAYS, MAX_GRACE_DAYS]`; otherwise `InvalidLeaseConfig`.
    /// The change is queued behind the admin timelock and applied by
    /// `execute_admin_change`, which emits `lease_set`.
    pub fn set_lease_config(
        env: Env,
        admin: Address,
        period_days: u32,
        grace_days: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        if period_days > 0
            && (period_days < constants::MIN_LEASE_PERIOD_DAYS
                || grace_days < constants::MIN_GRACE_DAYS
                || grace_days > constants::MAX_GRACE_DAYS)
        {
            return Err(ContractError::InvalidLeaseConfig);
        }
        let config = (period_days > 0).then(|| LeaseConfig {
            period_secs: Seconds::days(period_days as u64).get(),
            grace_secs: Seconds::days(grace_days as u64).get(),
        });
        access_control::queue_lease_config(&env, &admin, &config)
    }

    /// Current lease configuration. `period_secs` and `grace_secs` are
    /// wall-clock seconds.
    pub fn get_lease_config(env: Env) -> Option<LeaseConfig> {
        storage::get_lease_config(&env)
    }

    /// Extends the owner's lease by `periods`; returns the new expiry as a
    /// wall-clock timestamp in seconds.
    pub fn renew_folder(env: Env, owner: Address, periods: u32) -> Result<u64, ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::ECONOMICS)?;
        identity_map::renew_folder(&env, &owner, periods)
    }

    /// Lease expiry timestamp in seconds, or `None` for a permanent / unknown
    /// name.
    pub fn get_folder_expiry(env: Env, folder_name: String) -> Option<u64> {
        identity_map::get_folder_expiry(&env, &folder_name)
    }

    /// Returns the current claim fee configuration, if any.
    pub fn get_claim_fee(env: Env) -> Option<ClaimFee> {
        storage::get_claim_fee(&env)
    }

    /// Withdraws `amount` of `token` held by this contract to `to`. Only the
    /// withdrawable balance (`balance - liabilities`) can be withdrawn, and
    /// the rolling daily limit plus `MAX_WITHDRAW_PER_CALL` apply. Withdrawals
    /// above the timelock threshold or to a non-allowlisted destination are
    /// queued and must be executed via `execute_withdrawal` after the admin
    /// timelock.
    pub fn withdraw(
        env: Env,
        admin: Address,
        token: Address,
        to: Address,
        amount: i128,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::ECONOMICS)?;
        economics::withdraw(&env, &admin, &token, &to, amount)
    }

    /// Executes a previously queued withdrawal once its timelock has elapsed.
    pub fn execute_withdrawal(
        env: Env,
        admin: Address,
        withdrawal_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        economics::execute_withdrawal(&env, &admin, withdrawal_id)
    }

    /// Cancels a queued withdrawal before it is executed.
    pub fn cancel_withdrawal(
        env: Env,
        admin: Address,
        withdrawal_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        economics::cancel_withdrawal(&env, &admin, withdrawal_id)
    }

    /// Queues a change to the withdraw destination allowlist; executable after
    /// the admin timelock.
    pub fn queue_withdraw_destination(
        env: Env,
        admin: Address,
        destination: Address,
        allowed: bool,
    ) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        economics::queue_withdraw_destination(&env, &admin, &destination, allowed)
    }

    /// Executes a queued withdraw destination allowlist change.
    pub fn execute_withdraw_destination(
        env: Env,
        admin: Address,
        op_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        economics::execute_withdraw_destination(&env, &admin, op_id)
    }

    /// Returns whether `destination` is on the withdraw allowlist.
    pub fn is_withdraw_destination_allowed(env: Env, destination: Address) -> bool {
        economics::is_withdraw_destination_allowed(&env, &destination)
    }

    /// Returns the amount of `token` currently withdrawable by the treasury:
    /// `min(reported balance, tracked inflows) - liabilities`.
    pub fn withdrawable_balance(env: Env, token: Address) -> i128 {
        economics::withdrawable_balance(&env, &token)
    }

    /// Returns the contract-tracked token balance (fees and royalties that
    /// entered through tracked paths), independent of token-reported balance.
    pub fn tracked_balance(env: Env, token: Address) -> i128 {
        economics::tracked_balance(&env, &token)
    }

    // ── Royalties ─────────────────────────────────────────────────────────────

    /// Returns the royalties accrued to `designer` in `token` and not yet
    /// claimed.
    pub fn get_royalty_balance(env: Env, designer: Address, token: Address) -> i128 {
        royalties::get_royalty_balance(&env, &designer, &token)
    }

    /// Sets the referral share (basis points of the claim fee) paid to a
    /// referrer. `0` disables referrals; bounded by `MAX_REFERRAL_BPS`.
    pub fn set_referral_config(
        env: Env,
        admin: Address,
        referral_bps: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        royalties::set_referral_config(&env, &admin, referral_bps)
    }

    /// Returns the configured referral share in basis points (`0` = off).
    pub fn get_referral_bps(env: Env) -> u32 {
        storage::get_referral_bps(&env)
    }

    /// Claims `folder_name` for `owner`, crediting the owner of
    /// `referrer_name` with the configured referral share of the fee. The
    /// referrer must hold an active Folder and must not be `owner`; the share
    /// is accrued as a claimable balance and capped per period.
    pub fn claim_folder_ref(
        env: Env,
        owner: Address,
        folder_name: String,
        referrer_name: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        identity_map::claim_folder_ref(&env, &owner, &folder_name, &referrer_name)
    }

    /// Returns the referral balance accrued to `referrer` in `token` and not
    /// yet claimed.
    pub fn get_referral_balance(env: Env, referrer: Address, token: Address) -> i128 {
        royalties::get_referral_balance(&env, &referrer, &token)
    }

    /// Transfers the referrer's accrued referral balance in `token` out of the
    /// contract and returns the amount moved. Repeated calls return 0.
    pub fn claim_referral_rewards(
        env: Env,
        referrer: Address,
        token: Address,
    ) -> Result<i128, ContractError> {
        require_initialized(&env)?;
        royalties::claim_referral_rewards(&env, &referrer, &token)
    }

    /// Transfers the designer's accrued royalties in `token` out of the
    /// contract and returns the amount moved. Repeated calls return 0.
    pub fn claim_royalties(
        env: Env,
        designer: Address,
        token: Address,
    ) -> Result<i128, ContractError> {
        require_initialized(&env)?;
        royalties::claim_royalties(&env, &designer, &token)
    }

    /// Total accrued claimable royalty liabilities for `token`.
    pub fn get_liabilities(env: Env, token: Address) -> i128 {
        economics::liabilities(&env, &token)
    }

    /// Returns this contract's balance of `token`.
    pub fn treasury_balance(env: Env, token: Address) -> i128 {
        economics::treasury_balance(&env, &token)
    }

    // ── Royalties ─────────────────────────────────────────────────────────────

    /// Sets the address that receives template royalties. Admin only.
    pub fn set_treasury(
        env: Env,
        admin: Address,
        treasury: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        royalties::set_treasury(&env, &admin, &treasury)
    }

    /// Sets the royalty price for `template_id`. Admin only.
    pub fn set_template_price(
        env: Env,
        admin: Address,
        template_id: u32,
        price: TemplatePrice,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        royalties::set_template_price(&env, &admin, template_id, &price)
    }

    /// Removes the royalty price for `template_id`. Admin only.
    pub fn remove_template_price(
        env: Env,
        admin: Address,
        template_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        royalties::remove_template_price(&env, &admin, template_id)
    }

    /// Returns the configured royalty price for `template_id`, if any.
    pub fn get_template_price(env: Env, template_id: u32) -> Option<TemplatePrice> {
        royalties::get_template_price(&env, template_id)
    }

    /// Returns the contract version (`CONTRACT_VERSION`).
    pub fn version(_env: Env) -> u32 {
        constants::CONTRACT_VERSION
    }

    /// Admin-only, idempotent schema migration up to `CURRENT_STORAGE_VERSION`.
    /// Emits `migrated` with `[from, to]` only when the version actually moves.
    /// Converts pending recoveries and queued admin changes created under the
    /// old ledger-count base to wall-clock timestamps.
    ///
    /// Also eagerly rewrites every legacy layout (`FolderOwner(String)` →
    /// `FolderOwnerHash`, `TemplateList` → `TemplateCount`/`TemplatePage`),
    /// removing the legacy keys once the current ones are written. Running it
    /// repeatedly is a no-op, and the resulting state is identical to what
    /// lazy migration produces on access.
    pub fn migrate(env: Env, admin: Address) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        let from = storage::get_storage_version(&env);
        let to = storage::run_migration_step(&env, from)?;
        if to != from {
            recovery::migrate_pending_to_seconds(&env);
            access_control::migrate_pending_to_seconds(&env);
            events::migrated(&env, from, to);
        }
        storage::migrate_legacy_layouts(&env);
        Ok(())
    }

    /// Returns the current storage schema version.
    pub fn get_storage_version(env: Env) -> u32 {
        storage::get_storage_version(&env)
    }

    // ── Identity ──────────────────────────────────────────────────────────────

    pub fn claim_folder(
        env: Env,
        owner: Address,
        folder_name: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::CLAIMS)?;
        identity_map::claim_folder(&env, &owner, &folder_name)
    }

    /// Advisory, read-only preflight for `claim_folder`. No auth or writes.
    pub fn can_claim(
        env: Env,
        owner: Address,
        folder_name: String,
    ) -> Result<ClaimQuote, ContractError> {
        if !storage::is_initialized(&env) {
            return Err(ContractError::NotInitialized);
        }
        if storage::is_blocked(&env, &owner) {
            return Err(ContractError::AddressBlocked);
        }
        let plan = identity_map::check_claim(&env, &owner, &folder_name)?;
        Ok(ClaimQuote {
            fee: plan.fee.amount,
            fee_token: plan.fee.token,
            fee_treasury: plan.fee.treasury,
            expiry: plan.expiry,
        })
    }

    /// Phase 1 of a front-running-resistant claim. `commitment` is
    /// `sha256(folder_name_bytes || salt || owner_xdr)`; see `claim_commitment`.
    pub fn commit_claim(
        env: Env,
        owner: Address,
        commitment: BytesN<32>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::CLAIMS)?;
        identity_map::commit_claim(&env, &owner, &commitment)
    }

    /// Phase 2: reveals the committed name at least `MIN_REVEAL_DELAY` and at
    /// most `REVEAL_WINDOW` ledgers after `commit_claim`, then claims it.
    /// Both delays are ledger-count based (anti-front-running ordering).
    pub fn reveal_claim(
        env: Env,
        owner: Address,
        folder_name: String,
        salt: BytesN<32>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::CLAIMS)?;
        identity_map::reveal_claim(&env, &owner, &folder_name, &salt)
    }

    /// Computes the commitment `commit_claim` expects. Clients should compute
    /// it locally: simulating this call shows the name to the RPC node.
    pub fn claim_commitment(
        env: Env,
        owner: Address,
        folder_name: String,
        salt: BytesN<32>,
    ) -> BytesN<32> {
        identity_map::claim_commitment(&env, &owner, &folder_name, &salt)
    }

    /// Claims `folder_name` for `owner` with the fee paid by `sponsor`.
    /// Both must authorize. `max_fee` caps the fee the owner is willing to
    /// pay and `deadline_ledger` (a ledger sequence) bounds how long the
    /// owner's authorisation may be replayed; the claim fails with
    /// `SponsorshipExpired` once the ledger has passed.
    pub fn sponsored_claim(
        env: Env,
        sponsor: Address,
        owner: Address,
        folder_name: String,
        max_fee: i128,
        deadline_ledger: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::CLAIMS)?;
        identity_map::sponsored_claim(
            &env,
            &sponsor,
            &owner,
            &folder_name,
            max_fee,
            deadline_ledger,
        )
    }

    /// Admin-only removal of an abusive or impersonating name. The name is
    /// reserved, not reassigned. `reason_code`: 1 impersonation, 2 abuse,
    /// 3 legal.
    ///
    /// Revocation is complete: name mappings, owner records, portfolio token
    /// ownership, pending claim commits, guardian config, in-flight recovery,
    /// text records, payment address and template usage are all cleaned up and
    /// reported in a single `folder_rv` event.
    pub fn revoke_folder(
        env: Env,
        admin: Address,
        folder_name: String,
        reason_code: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        identity_map::revoke_folder(&env, &admin, &folder_name, reason_code)
    }

    /// Revokes up to `MAX_MODERATION_BATCH` folders atomically (#358).
    ///
    /// All-or-nothing: the batch length is checked and every name must resolve
    /// to an owner before the first revocation, so an unknown name leaves no
    /// partial state. A name that is already revoked is a no-op item: it does
    /// not fail the batch and emits no per-item event. Emits one `folder_rv`
    /// event per revoked name plus a single `mod_batch` summary event, and
    /// records one admin log entry for the batch.
    pub fn revoke_folders(
        env: Env,
        admin: Address,
        items: Vec<(String, u32)>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        validate_moderation_batch_len(items.len())?;
        for item in items.iter() {
            let (folder_name, _) = item;
            if storage::get_revocation(&env, &folder_name).is_some() {
                continue;
            }
            if identity_map::get_folder(&env, &folder_name).is_err() {
                return Err(ContractError::FolderNotFound);
            }
        }
        let mut applied: u32 = 0;
        for item in items.iter() {
            let (folder_name, reason_code) = item;
            if storage::get_revocation(&env, &folder_name).is_some() {
                continue;
            }
            identity_map::revoke_folder(&env, &admin, &folder_name, reason_code)?;
            applied = applied.saturating_add(1);
        }
        events::moderation_batch(&env, &admin, symbol_short!("revoke"), applied);
        storage::append_admin_log(
            &env,
            &admin,
            symbol_short!("rev_b"),
            AdminSubject::Address(admin.clone()),
        );
        Ok(())
    }

    /// The revocation record of `folder_name`, if an admin revoked it.
    pub fn get_revocation(env: Env, folder_name: String) -> Option<Revocation> {
        storage::get_revocation(&env, &folder_name)
    }

    pub fn get_folder(env: Env, folder_name: String) -> Result<Address, ContractError> {
        identity_map::get_folder(&env, &folder_name)
    }

    pub fn get_identity(env: Env, owner: Address) -> Result<String, ContractError> {
        identity_map::get_identity(&env, &owner)
    }

    // ── Text records ──────────────────────────────────────────────────────────

    /// Sets a text record for `owner`'s Folder. Owner only.
    pub fn set_record(
        env: Env,
        owner: Address,
        key: String,
        value: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        identity_map::set_record(&env, &owner, &key, &value)
    }

    /// Removes a text record from `owner`'s Folder. Owner only.
    pub fn remove_record(
        env: Env,
        owner: Address,
        key: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        identity_map::remove_record(&env, &owner, &key)
    }

    /// Returns the text record stored under `key` for `owner`, if any.
    pub fn get_record(env: Env, owner: Address, key: String) -> Option<TextRecord> {
        validation::require_valid_record_key_string(&key).ok()?;
        let folder_name = storage::get_owner_folder(&env, &owner)?;
        let key = string_to_symbol(&env, &key);
        identity_map::get_record(&env, &folder_name, &key).ok()
    }

    // ── Payment address ───────────────────────────────────────────────────────

    /// Sets the payment address for `owner`'s Folder. Owner only.
    pub fn set_payment_address(
        env: Env,
        owner: Address,
        payment: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        identity_map::set_payment_address(&env, &owner, &payment)
    }

    /// Clears the payment address for `owner`'s Folder. Owner only.
    pub fn clear_payment_address(env: Env, owner: Address) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        identity_map::clear_payment_address(&env, &owner)
    }

    /// Resolves the payment address for `folder_name`, falling back to the
    /// Folder owner when no payment address is set.
    pub fn resolve_payment(env: Env, folder_name: String) -> Option<PaymentAddress> {
        identity_map::resolve_payment(&env, &folder_name).ok()
    }

    // ── Recovery ──────────────────────────────────────────────────────────────

    /// Sets the guardian list for `owner`'s Folder. Owner only.
    pub fn set_guardians(
        env: Env,
        owner: Address,
        guardians: Vec<Address>,
        threshold: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        recovery::set_guardians(&env, &owner, &guardians, threshold)
    }

    /// Returns the guardian configuration for `owner`, if any.
    pub fn get_guardians(env: Env, owner: Address) -> Option<GuardianConfig> {
        recovery::get_guardians(&env, &owner)
    }

    /// Starts a guardian recovery for `owner`, proposing `new_owner`.
    /// `new_owner` must not be blocked. Caller must be a guardian.
    pub fn initiate_recovery(
        env: Env,
        guardian: Address,
        owner: Address,
        new_owner: Address,
    ) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        recovery::initiate_recovery(&env, &guardian, &owner, &new_owner)
    }

    /// Approves an open recovery request. Caller must be a guardian.
    pub fn approve_recovery(
        env: Env,
        guardian: Address,
        request_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        recovery::approve_recovery(&env, &guardian, request_id)
    }

    /// Executes an approved recovery request once the timelock has elapsed.
    pub fn execute_recovery(env: Env, request_id: u32) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        recovery::execute_recovery(&env, request_id)
    }

    /// Cancels an open recovery request. Owner or guardian only.
    pub fn cancel_recovery(
        env: Env,
        caller: Address,
        request_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        recovery::cancel_recovery(&env, &caller, request_id)
    }

    /// Returns the recovery request with `request_id`, if any.
    pub fn get_recovery_request(env: Env, request_id: u32) -> Option<RecoveryRequest> {
        recovery::get_recovery_request(&env, request_id)
    }

    /// Sets the payment address for `owner`'s name. The payment target must
    /// not be blocked.
    pub fn set_payment_address(
        env: Env,
        owner: Address,
        payment_address: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        identity_map::set_payment_address(&env, &owner, &payment_address)
    }

    /// Clears the payment address for `owner`'s Folder. Owner only.
    pub fn clear_payment_address(env: Env, owner: Address) -> Result<(), ContractError> {
        require_initialized(&env)?;
        identity_map::clear_payment_address(&env, &owner)
    }

    /// Returns the payment address configured for `owner`, if any.
    pub fn get_payment_address(env: Env, owner: Address) -> Option<Address> {
        let folder_name = storage::get_owner_folder(&env, &owner)?;
        identity_map::get_payment_address(&env, &folder_name)
    }

    // ── Cross-contract resolver interface ─────────────────────────────────────

    /// Resolves a Folder name to its owner. Returns `None` unless the name is
    /// in `LeaseState::Active` (grace, released, revoked and unknown names all
    /// resolve to `None`), matching `get_folder` semantics without errors.
    pub fn resolve(env: Env, folder_name: String) -> Option<Address> {
        identity_map::resolve(&env, &folder_name)
    }

    /// Reverse lookup: returns the Folder name owned by `owner`, or `None` if
    /// the owner has no name in `LeaseState::Active`.
    pub fn reverse(env: Env, owner: Address) -> Option<String> {
        identity_map::reverse(&env, &owner)
    }

    /// Like `resolve`, but reports the lease state and expiry so integrators
    /// can distinguish active, grace, released, revoked and unknown names.
    pub fn resolve_with_status(env: Env, folder_name: String) -> ResolveResult {
        identity_map::resolve_with_status(&env, &folder_name)
    }

    // ── Templates ─────────────────────────────────────────────────────────────

    pub fn register_template(
        env: Env,
        admin: Address,
        template_id: u32,
        metadata_uri: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::register_template(&env, &admin, template_id, &metadata_uri)
    }

    /// Registers a batch of `(template_id, metadata_uri)` items atomically.
    pub fn register_templates(
        env: Env,
        admin: Address,
        items: Vec<(u32, String)>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::register_templates(&env, &admin, &items)
    }

    pub fn get_template(env: Env, template_id: u32) -> Result<Template, ContractError> {
        template_registry::get_template(&env, template_id)
    }

    /// Sets the queryable metadata (`category`, `tags`, schema range) for
    /// `template_id`. Admin or the template's designer only. Emits
    /// `tpl_meta`.
    pub fn set_template_meta(
        env: Env,
        caller: Address,
        template_id: u32,
        meta: TemplateMeta,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        template_registry::set_template_meta(&env, &caller, template_id, &meta)
    }

    /// Returns the metadata stored for `template_id`, if any.
    pub fn get_template_meta(env: Env, template_id: u32) -> Option<TemplateMeta> {
        template_registry::get_template_meta(&env, template_id)
    }

    /// Lists template IDs registered under `category`, paginated by `start`
    /// and `limit` (bounded by the per-category index cap).
    pub fn list_templates_by_category(
        env: Env,
        category: soroban_sdk::Symbol,
        start: u32,
        limit: u32,
    ) -> Vec<u32> {
        template_registry::list_templates_by_category(&env, &category, start, limit)
    }

    pub fn get_template_hash(env: Env, template_id: u32) -> Option<BytesN<32>> {
        storage::get_template_hash(&env, template_id)
    }

    pub fn list_templates(env: Env) -> Vec<u32> {
        template_registry::list_templates(&env)
    }

    /// Returns up to 25 templates starting at the given index in registration order.
    pub fn list_templates_page(env: Env, start: u32, limit: u32) -> Vec<Template> {
        template_registry::list_templates_page(&env, start, limit)
    }

    pub fn set_user_template(
        env: Env,
        owner: Address,
        template_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::set_user_template(&env, &owner, template_id)
    }

    /// Returns the template ID currently assigned to the owner's Folder.
    pub fn get_user_template(env: Env, owner: Address) -> Option<u32> {
        storage::get_user_template(&env, &owner)
    }

    pub fn submit_template(
        env: Env,
        designer: Address,
        metadata_uri: String,
    ) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::submit_template(&env, &designer, &metadata_uri)
    }

    pub fn approve_submission(
        env: Env,
        admin: Address,
        submission_id: u32,
        template_id: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::approve_submission(&env, &admin, submission_id, template_id)
    }

    pub fn reject_submission(
        env: Env,
        admin: Address,
        submission_id: u32,
        reason_code: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        template_registry::reject_submission(&env, &admin, submission_id, reason_code)
    }

    pub fn get_template_designer(env: Env, template_id: u32) -> Option<Address> {
        storage::get_template_designer(&env, template_id)
    }

    pub fn get_template_usage(env: Env, template_id: u32) -> u32 {
        storage::get_template_usage(&env, template_id)
    }

    // ── Portfolio ─────────────────────────────────────────────────────────────

    pub fn mint_portfolio(
        env: Env,
        owner: Address,
        template_id: u32,
        ipfs_cid: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::MINTS)?;
        nft_mint::mint_portfolio(&env, &owner, template_id, &ipfs_cid)
    }

    /// Advisory, read-only preflight for `mint_portfolio`. No auth or writes.
    pub fn can_mint(
        env: Env,
        owner: Address,
        template_id: u32,
        ipfs_cid: String,
    ) -> Result<MintQuote, ContractError> {
        if !storage::is_initialized(&env) {
            return Err(ContractError::NotInitialized);
        }
        let plan = nft_mint::plan_mint_portfolio(&env, &owner, template_id, &ipfs_cid)?;
        Ok(MintQuote { royalty: plan.royalty.amount })
    }

    /// Claims `folder_name` and mints the owner's portfolio atomically: one
    /// signature, and a failure leaves no partial state.
    pub fn claim_and_mint(
        env: Env,
        owner: Address,
        folder_name: String,
        template_id: u32,
        ipfs_cid: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::CLAIMS)?;
        require_feature_enabled(&env, Feature::MINTS)?;
        nft_mint::claim_and_mint(&env, &owner, &folder_name, template_id, &ipfs_cid)
    }

    /// Like `claim_and_mint`, but lets the caller prepay a longer rent
    /// horizon: `ttl_ledgers` is the number of ledgers every persistent entry
    /// created by the claim should stay live for. `None` keeps the default
    /// horizon (`PERSISTENT_BUMP_AMOUNT`). Values above the host's
    /// `max_entry_ttl` are rejected with `InvalidTtl`.
    pub fn claim_and_mint_v2(
        env: Env,
        owner: Address,
        folder_name: String,
        template_id: u32,
        ipfs_cid: String,
        ttl_ledgers: Option<u32>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::claim_and_mint_v2(
            &env,
            &owner,
            &folder_name,
            template_id,
            &ipfs_cid,
            ttl_ledgers,
        )
    }

    pub fn update_portfolio(
        env: Env,
        owner: Address,
        ipfs_cid: String,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::UPDATES)?;
        nft_mint::update_portfolio(&env, &owner, &ipfs_cid)
    }

    /// Updates the owner's portfolio CID and, atomically, the Merkle root of
    /// its canonical sections. Owner only.
    pub fn update_portfolio_v2(
        env: Env,
        owner: Address,
        ipfs_cid: String,
        root: BytesN<32>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::update_portfolio_v2(&env, &owner, &ipfs_cid, &root)
    }

    /// Returns the Merkle root of `owner`'s portfolio sections, if set.
    pub fn get_portfolio_root(env: Env, owner: Address) -> Option<BytesN<32>> {
        storage::get_portfolio_root(&env, &owner)
    }

    /// Verifies that `leaf` is the section at `index` of `owner`'s portfolio
    /// Merkle tree. Read-only: verifiers do not need to trust the backend.
    /// Proofs longer than `MAX_MERKLE_PROOF_LEN` are rejected.
    pub fn verify_section(
        env: Env,
        owner: Address,
        leaf: Bytes,
        proof: Vec<BytesN<32>>,
        index: u32,
    ) -> Result<bool, ContractError> {
        nft_mint::verify_section(&env, &owner, &leaf, &proof, index)
    }

    /// Returns the visibility of `owner`'s portfolio (`Public` when unset).
    pub fn get_portfolio_visibility(env: Env, owner: Address) -> PortfolioVisibility {
        storage::get_portfolio_visibility(&env, &owner)
    }

    /// Sets the visibility of `owner`'s portfolio. Owner only.
    pub fn set_portfolio_visibility(
        env: Env,
        owner: Address,
        visibility: PortfolioVisibility,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::set_portfolio_visibility(&env, &owner, visibility)
    }

    /// Publishes a wrapped symmetric key for `viewer` to read `owner`'s
    /// private portfolio. Owner only; `wrapped_key` is bounded in size and is
    /// never emitted in events.
    pub fn grant_access(
        env: Env,
        owner: Address,
        viewer: Address,
        wrapped_key: Bytes,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::grant_access(&env, &owner, &viewer, &wrapped_key)
    }

    /// Revokes `viewer`'s access grant for `owner`'s portfolio. Owner only.
    /// Revocation does not un-share content already downloaded; key rotation
    /// is the real revocation.
    pub fn revoke_access(
        env: Env,
        owner: Address,
        viewer: Address,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::revoke_access(&env, &owner, &viewer)
    }

    /// Returns the wrapped key granted by `owner` to `viewer`, if any.
    pub fn get_grant(env: Env, owner: Address, viewer: Address) -> Option<Bytes> {
        nft_mint::get_grant(&env, &owner, &viewer)
    }


    /// Advisory, read-only preflight for `update_portfolio`. No auth or writes.
    pub fn can_update(
        env: Env,
        owner: Address,
        ipfs_cid: String,
    ) -> Result<UpdateQuote, ContractError> {
        if !storage::is_initialized(&env) {
            return Err(ContractError::NotInitialized);
        }
        let plan = nft_mint::plan_update_portfolio(&env, &owner, &ipfs_cid)?;
        Ok(UpdateQuote { previous_cid: plan.previous_cid })
    }


    /// Updates the portfolio of the owner derived from `owner_pubkey` using an
    /// off-chain ed25519 signature over `(contract, network, owner, cid,
    /// nonce, deadline)`. Any relayer may submit; the owner pays no fees.
    /// `nonce` must be the owner's next monotonic nonce and `deadline` is a
    /// ledger sequence after which the signature is rejected.
    pub fn update_portfolio_signed(
        env: Env,
        owner_pubkey: BytesN<32>,
        ipfs_cid: String,
        nonce: u64,
        deadline: u32,
        sig: BytesN<64>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::update_portfolio_signed(
            &env,
            &owner_pubkey,
            &ipfs_cid,
            nonce,
            Ledgers::new(deadline),
            &sig,
        )
    }

    /// Applies a bounded batch of signed portfolio updates atomically. The
    /// batch size is capped at `MAX_SIGNED_UPDATE_BATCH`.
    pub fn batch_update_signed(
        env: Env,
        updates: Vec<SignedUpdate>,
    ) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        nft_mint::batch_update_signed(&env, &updates)
    }

    /// Sets the minimum number of ledgers between portfolio updates per owner
    /// (0 disables the limit, max `MAX_UPDATE_INTERVAL_LEDGERS`). The delay is
    /// ledger-count based. Emits `upd_int [admin, ledgers]`.
    pub fn set_min_update_interval(
        env: Env,
        admin: Address,
        ledgers: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        nft_mint::set_min_update_interval(&env, &admin, Ledgers::new(ledgers))
    }

    /// Returns the active fee mode (Disabled, Flat or Tiered). Pure read: no
    /// state is written.
    pub fn get_fee_mode(env: Env) -> FeeMode {
        pricing::get_fee_mode(&env)
    }

    /// Configures the global and per-sponsor claim throughput limits.
    /// `window_ledgers == 0` disables limiting. Queued behind the admin
    /// timelock and applied by `execute_admin_change`.
    pub fn set_claim_limits(
        env: Env,
        admin: Address,
        max_claims_per_window: u32,
        window_ledgers: u32,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        access_control::require_admin(&env, &admin)?;
        access_control::queue_claim_limits(
            &env,
            &admin,
            max_claims_per_window,
            window_ledgers,
        )
    }

    /// Returns the active claim throughput limits, if configured.
    pub fn get_claim_limits(env: Env) -> Option<ClaimLimits> {
        storage::get_claim_limits(&env)
    }

    /// Minimum number of ledgers between portfolio updates (0 = unlimited).
    pub fn get_min_update_interval(env: Env) -> u32 {
        storage::get_min_update_interval(&env)
    }

    pub fn get_portfolio(env: Env, owner: Address) -> Result<PortfolioNFT, ContractError> {
        nft_mint::get_portfolio(&env, &owner)
    }

    /// Sequential token ID of the owner's portfolio (`TokenNotFound` if the
    /// owner has no portfolio or it predates token IDs and was not backfilled).
    pub fn token_of(env: Env, owner: Address) -> Result<u64, ContractError> {
        nft_mint::token_of(&env, &owner)
    }

    /// Owner of portfolio token `token_id` (`TokenNotFound` if unassigned).
    /// Also the SEP-0050 `owner_of`.
    pub fn owner_of(env: Env, token_id: u64) -> Result<Address, ContractError> {
        nft_mint::owner_of(&env, token_id)
    }

    /// Admin only, idempotent: assigns a token ID to a portfolio minted
    /// before token IDs existed and returns it.
    pub fn backfill_token_id(
        env: Env,
        admin: Address,
        owner: Address,
    ) -> Result<u64, ContractError> {
        require_initialized(&env)?;
        require_feature_enabled(&env, Feature::MINTS)?;
        nft_mint::backfill_token_id(&env, &admin, &owner)
    }

    /// The owner's last `MAX_CID_HISTORY` (10) portfolio CIDs with the ledger
    /// timestamp each was set at, oldest first. Empty if never minted.
    pub fn get_portfolio_history(env: Env, owner: Address) -> Vec<CidEntry> {
        nft_mint::get_portfolio_history(&env, &owner)
    }

    /// Returns `true` when `owner` has a portfolio that is not `Hidden`.
    /// `Flagged` portfolios still verify (the flag is advisory and surfaced
    /// through `get_portfolio_status`); `Hidden` ones do not. Private
    /// portfolios verify as `true` only for their owner; other viewers must
    /// hold a grant.
    pub fn verify_portfolio(env: Env, owner: Address) -> Result<bool, ContractError> {
        nft_mint::verify_portfolio(&env, &owner)
    }

    /// Visibility-aware verification: returns `true` when `viewer` may verify
    /// `owner`'s portfolio. Public portfolios verify for everyone (unless
    /// `Hidden`); private portfolios verify only for the owner or a viewer
    /// holding an active grant.
    pub fn verify_portfolio_for(
        env: Env,
        owner: Address,
        viewer: Address,
    ) -> Result<bool, ContractError> {
        nft_mint::verify_portfolio_for(&env, &owner, &viewer)
    }


    // ── Import ────────────────────────────────────────────────────────────────

    /// Admin-only bulk import of state records into a fresh deployment. Only
    /// callable during the `Importing` phase; writes records without fees and
    /// emits only `imported`. Records the snapshot root for later
    /// verification.
    pub fn import_batch(
        env: Env,
        admin: Address,
        records: Vec<ImportRecord>,
    ) -> Result<(), ContractError> {
        require_initialized(&env)?;
        storage::import_batch(&env, &admin, &records)
    }

    /// Admin-only: ends the `Importing` phase and permanently disables
    /// `import_batch`. Emits `import_done`.
    pub fn finish_import(env: Env, admin: Address) -> Result<(), ContractError> {
        require_initialized(&env)?;
        storage::finish_import(&env, &admin)
    }

    // ── Config ────────────────────────────────────────────────────────────────

    /// Returns the client-facing validation rules and limits. Pure read: no
    /// state is written and no TTL is extended.
    ///
    /// Units: `day_in_ledgers`, `min_reveal_delay_ledgers`,
    /// `reveal_window_ledgers`, `admin_timelock_ledgers` and
    /// `max_update_interval_ledgers` are ledger counts; `admin_timelock_secs`,
    /// `recovery_delay_secs` and `seconds_per_day` are wall-clock seconds.
    pub fn get_limits(env: Env) -> Limits {
        Limits {
            min_folder_label_len: constants::MIN_FOLDER_LABEL_LEN,
            max_folder_name_len: constants::MAX_FOLDER_NAME_LEN,
            folder_suffix: String::from_bytes(&env, constants::FOLDER_SUFFIX),
            min_ipfs_cid_len: constants::MIN_IPFS_CID_LEN,
            max_ipfs_cid_len: constants::MAX_IPFS_CID_LEN,
            metadata_uri_scheme: String::from_bytes(&env, constants::METADATA_URI_SCHEME),
            max_metadata_uri_len: constants::MAX_METADATA_URI_LEN,
            max_templates: constants::MAX_TEMPLATES,
            max_admins: constants::MAX_ADMINS,
            day_in_ledgers: constants::DAY_IN_LEDGERS,
            seconds_per_day: constants::SECONDS_PER_DAY,
            min_reveal_delay_ledgers: constants::MIN_REVEAL_DELAY,
            reveal_window_ledgers: constants::REVEAL_WINDOW,
            admin_timelock_ledgers: constants::ADMIN_TIMELOCK_LEDGERS,
            admin_timelock_secs: constants::ADMIN_TIMELOCK_SECS,
            recovery_delay_secs: constants::RECOVERY_DELAY_SECS,
            max_update_interval_ledgers: constants::MAX_UPDATE_INTERVAL_LEDGERS,
            persistent_bump_amount: constants::PERSISTENT_BUMP_AMOUNT,
            persistent_lifetime_threshold: constants::PERSISTENT_LIFETIME_THRESHOLD,
            instance_bump_amount: constants::INSTANCE_BUMP_AMOUNT,
            instance_lifetime_threshold: constants::INSTANCE_LIFETIME_THRESHOLD,
            max_lease_horizon_secs: constants::MAX_LEASE_HORIZON_SECS,
            min_reveal_delay: constants::MIN_REVEAL_DELAY,
            reveal_window: constants::REVEAL_WINDOW,
            recovery_delay: constants::RECOVERY_DELAY,
            max_guardians: constants::MAX_GUARDIANS,
            max_cid_history: constants::MAX_CID_HISTORY,
        }
    }

    // ── TTL ───────────────────────────────────────────────────────────────────

    /// Extends the TTL of all persistent keys belonging to `owner`. Callable
    /// without auth; does not modify any data. Returns the number of keys
    /// extended (missing keys are skipped).
    pub fn extend_owner_ttl(env: Env, owner: Address) -> u32 {
        storage::extend_owner_ttl(&env, &owner)
    }

    /// Extends the TTL of all persistent keys belonging to `owner` to
    /// `ledgers` ledgers from now, bounded by the host's `max_entry_ttl`.
    /// Callable without auth; does not modify any data. Returns the number of
    /// keys extended (missing keys are skipped). Fails with `InvalidTtl` when
    /// `ledgers` is zero or exceeds `max_entry_ttl`.
    pub fn extend_owner_ttl_to(
        env: Env,
        owner: Address,
        ledgers: u32,
    ) -> Result<u32, ContractError> {
        storage::extend_owner_ttl_to(&env, &owner, ledgers)
    }


    /// Extends the TTL of all persistent keys for each owner in `owners`,
    /// skipping missing keys. The batch is capped at
    /// `MAX_EXTEND_OWNERS_BATCH`. Callable without auth; returns the number of
    /// keys extended.
    pub fn extend_owners_ttl(env: Env, owners: Vec<Address>) -> Result<u32, ContractError> {
        require_initialized(&env)?;
        storage::extend_owners_ttl(&env, &owners)
    }

    /// Extends the TTL of the template entry and the template list. Callable
    /// without auth; does not modify any data. Returns the number of keys
    /// extended (missing keys are skipped).
    pub fn extend_template_ttl(env: Env, template_id: u32) -> u32 {
        storage::extend_template_ttl(&env, template_id)
    }
}
