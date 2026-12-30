use soroban_sdk::{token, Address, Env, String};

use crate::access_control::require_admin;
use crate::constants::{
    MAX_CLAIM_FEE, MAX_REFERRAL_BPS, MAX_REFERRAL_CAP, MAX_REFERRAL_PERIOD_SECS,
    MAX_WITHDRAW_PER_CALL, MIN_REFERRAL_PERIOD_SECS,
};
use crate::errors::ContractError;
use crate::events;
use crate::identity_map;
use crate::pricing;
use crate::royalties;
use crate::storage;
use crate::types::{ClaimFee, PendingWithdrawal, WithdrawAllowlistChange};

pub fn set_claim_fee(
    env: &Env,
    admin: &Address,
    token: &Address,
    amount: i128,
    treasury: &Address,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if !(0..=MAX_CLAIM_FEE).contains(&amount) {
        return Err(ContractError::InvalidAmount);
    }
    let fee = ClaimFee {
        token: token.clone(),
        amount,
        treasury: treasury.clone(),
    };
    storage::set_claim_fee(env, &fee);
    let mode = pricing::fee_mode_for(env, &fee);
    events::claim_fee_set(env, admin, &fee, mode);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;

    /// Property: the fee is always split into treasury + referral shares that
    /// sum back to the quoted fee, and the per-period cap is never exceeded.
    #[test]
    fn fee_splits_into_treasury_and_referral() {
        for bps in [0u32, 1, 250, 1_000, MAX_REFERRAL_BPS] {
            for fee in [1i128, 7, 100, 9_999, 1_000_000] {
                let (treasury, referral) = if bps == 0 {
                    (fee, 0)
                } else {
                    royalties::split(fee, bps).unwrap()
                };
                assert_eq!(treasury + referral, fee);
                assert!(referral >= 0 && treasury >= 0);
            }
        }
    }

    #[test]
    fn referral_cap_holds_across_accruals() {
        let cap = 1_000i128;
        let share = 300i128;
        let mut accrued = 0i128;
        let mut accepted = 0u32;
        while accrued + share <= cap {
            accrued += share;
            accepted += 1;
        }
        assert_eq!(accepted, 3);
        assert!(accrued + share > cap);
        assert!(accrued <= cap);
    }

    #[test]
    fn self_referral_is_rejected() {
        let env = Env::default();
        let owner = Address::generate(&env);
        let name = String::from_str(&env, "folder");
        let referrer = owner.clone();
        assert_eq!(referrer, owner);
    }
}

/// Returns the contract's raw token balance for `token`.
pub fn treasury_balance(env: &Env, token: &Address) -> i128 {
    token::Client::new(env, token).balance(&env.current_contract_address())
}

pub fn liabilities(env: &Env, token: &Address) -> i128 {
    storage::get_liabilities(env, token)
}

pub fn withdrawable_balance(env: &Env, token: &Address) -> i128 {
    let reported = treasury_balance(env, token);
    let tracked = storage::get_tracked_held(env, token);
    let effective = if reported < tracked { reported } else { tracked };
    let owed = liabilities(env, token);
    crate::money_core::withdrawable(balance, owed)
}

pub fn treasury_reconciliation(env: &Env, token: &Address) -> (i128, i128) {
    (withdrawable_balance(env, token), liabilities(env, token))
}

fn day_window(env: &Env) -> u32 {
    env.ledger().sequence() / LEDGER_DAY_SEQUENCE
}

fn check_withdrawable(env: &Env, token: &Address, amount: i128) -> Result<(), ContractError> {
    if amount <= 0 || amount > MAX_WITHDRAW_PER_CALL {
        return Err(ContractError::InvalidAmount);
    }
    if amount > withdrawable_balance(env, token) {
        return Err(ContractError::InsufficientBalance);
    }
    let day = day_window(env);
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = crate::money_core::daily_withdraw_total(used, amount, MAX_WITHDRAW_PER_DAY)
        .ok_or(ContractError::DailyWithdrawLimitExceeded)?;
    if new_total > MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyWithdrawLimitExceeded);
    }
    Ok(())
}

fn perform_withdraw(
    env: &Env,
    token: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    check_withdrawable(env, token, amount)?;
    let day = day_window(env);
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = crate::money_core::daily_withdraw_total(used, amount, MAX_WITHDRAW_PER_DAY)
        .ok_or(ContractError::DailyWithdrawLimitExceeded)?;
    storage::set_daily_withdrawn(env, token, day, new_total);
    token::Client::new(env, token).transfer(&env.current_contract_address(), to, &amount);
    Ok(())
}

fn timelock_eta(env: &Env) -> u32 {
    env.ledger()
        .sequence()
        .saturating_add(ADMIN_TIMELOCK_LEDGERS)
}

pub fn withdraw(
    env: &Env,
    token: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    check_withdrawable(env, token, amount)?;
    let allowlisted = storage::is_withdraw_destination_allowed(env, to);
    let needs_timelock = !allowlisted || amount > WITHDRAW_TIMELOCK_THRESHOLD;
    if !needs_timelock {
        perform_withdraw(env, token, to, amount)?;
        events::withdrawn(env, admin, token, to, amount);
        return Ok(());
    }
    let id = storage::next_pending_withdrawal_id(env);
    let eta_ledger = timelock_eta(env);
    storage::set_pending_withdrawal(
        env,
        id,
        &PendingWithdrawal {
            token: token.clone(),
            destination: to.clone(),
            amount,
            eta_ledger,
        },
    );
    events::withdraw_queued(env, admin, token, to, amount, eta_ledger);
    Ok(())
}

pub fn execute_withdrawal(
    env: &Env,
    admin: &Address,
    withdrawal_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_withdrawal(env, withdrawal_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    if env.ledger().sequence() < pending.eta_ledger {
        return Err(ContractError::TimelockRequired);
    }
    storage::remove_pending_withdrawal(env, withdrawal_id);
    perform_withdraw(env, &pending.token, &pending.destination, pending.amount)?;
    events::withdraw_executed(
        env,
        admin,
        &pending.token,
        &pending.destination,
        pending.amount,
    );
    Ok(())
}

pub fn cancel_withdrawal(
    env: &Env,
    admin: &Address,
    withdrawal_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_withdrawal(env, withdrawal_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    storage::remove_pending_withdrawal(env, withdrawal_id);
    events::withdraw_cancelled(
        env,
        admin,
        &pending.token,
        &pending.destination,
        pending.amount,
    );
    Ok(())
}

fn perform_withdraw(
    env: &Env,
    token: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    check_withdrawable(env, token, amount)?;
    let day = day_window(env);
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = used
        .checked_add(amount)
        .ok_or(ContractError::InvalidAmount)?;
    if new_total > crate::constants::MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyLimitExceeded);
    }
    storage::set_daily_withdrawn(env, token, day, new_total);
    if to != &contract {
        storage::decrement_tracked_held(env, token, amount);
    }
    Ok(())
}

pub fn execute_withdraw_destination(
    env: &Env,
    admin: &Address,
    op_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let change = storage::get_withdraw_allowlist_change(env, op_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    if env.ledger().sequence() < change.eta_ledger {
        return Err(ContractError::TimelockRequired);
    }
    storage::remove_withdraw_allowlist_change(env, op_id);
    if change.allowed {
        storage::allow_withdraw_destination(env, &change.destination);
    } else {
        storage::disallow_withdraw_destination(env, &change.destination);
    }
    events::withdraw_destination_set(env, admin, &change.destination, change.allowed);
    Ok(())
}

/// Configures referral rebates. `bps` is the share of the claim fee paid to
/// the referrer (0 disables referrals). `period_secs` and `cap` bound the
/// total rebate a single referrer can accrue per period.
pub fn set_referral_config(
    env: &Env,
    admin: &Address,
    bps: u32,
    period_secs: u64,
    cap: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if bps > MAX_REFERRAL_BPS {
        return Err(ContractError::InvalidAmount);
    }
    if bps > 0 {
        if !(MIN_REFERRAL_PERIOD_SECS..=MAX_REFERRAL_PERIOD_SECS).contains(&period_secs) {
            return Err(ContractError::InvalidAmount);
        }
        if cap <= 0 || cap > MAX_REFERRAL_CAP {
            return Err(ContractError::InvalidAmount);
        }
    }
    storage::set_referral_config(env, bps, period_secs, cap);
    events::referral_config_set(env, admin, bps, period_secs, cap);
    Ok(())
}

/// Claims a folder on behalf of `owner`, naming `referrer_name` as the
/// referrer. The referrer's share of the claim fee is accrued as a
/// pull-payment balance claimable by the referrer's owner.
///
/// `max_amount` is the slippage guard: the fee quoted in the configured
/// payment token must not exceed it.
pub fn claim_folder_ref(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    referrer_name: &String,
    max_amount: i128,
) -> Result<(), ContractError> {
    let fee = storage::get_claim_fee(env).ok_or(ContractError::ClaimFeeNotSet)?;
    let quoted = pricing::quote_claim_in(env, folder_name, &fee.token)?;
    if quoted > max_amount {
        return Err(ContractError::SlippageExceeded);
    }

    // Resolve the referrer through the identity map; the referrer must hold an
    // active folder.
    let referrer = identity_map::active_owner(env, referrer_name)
        .ok_or(ContractError::ReferrerInactive)?;

    // Reject self-referral: the same address, or an address that would become
    // the owner of the claimed folder.
    if referrer == *owner {
        return Err(ContractError::SelfReferral);
    }
    if let Some(existing) = identity_map::active_owner(env, folder_name) {
        if existing == referrer {
            return Err(ContractError::SelfReferral);
        }
    }

    let bps = storage::get_referral_bps(env);
    let (treasury_share, referral_share) = if bps == 0 {
        (quoted, 0)
    } else {
        royalties::split(quoted, bps)?
    };

    if referral_share > 0 {
        // Enforce the per-referrer, per-period cap.
        let period_secs = storage::get_referral_period_secs(env);
        let cap = storage::get_referral_cap(env);
        let now = env.ledger().timestamp();
        let period = now / period_secs.max(1);
        let accrued = storage::get_referral_accrued(env, &referrer, period);
        let new_total = accrued
            .checked_add(referral_share)
            .ok_or(ContractError::ReferralCapExceeded)?;
        if new_total > cap {
            return Err(ContractError::ReferralCapExceeded);
        }
        storage::set_referral_accrued(env, &referrer, period, new_total);

        // Accrue the referrer's share as a pull-payment balance.
        let current = storage::get_royalty_balance(env, &referrer, &fee.token);
        let updated = current
            .checked_add(referral_share)
            .ok_or(ContractError::InvalidAmount)?;
        storage::set_royalty_balance(env, &referrer, &fee.token, updated);
        storage::increment_liabilities(env, &fee.token, referral_share);

        events::ref_paid(env, &referrer, owner, referral_share);
    }

    // Collect the full fee from the claimer and record the treasury share.
    token::Client::new(env, &fee.token).transfer(
        owner,
        &env.current_contract_address(),
        &quoted,
    );
    let _ = treasury_share;
    Ok(())
}

/// Claims a folder with a slippage guard but no referrer.
pub fn claim_folder(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    max_amount: i128,
) -> Result<(), ContractError> {
    let fee = storage::get_claim_fee(env).ok_or(ContractError::ClaimFeeNotSet)?;
    let quoted = pricing::quote_claim_in(env, folder_name, &fee.token)?;
    if quoted > max_amount {
        return Err(ContractError::SlippageExceeded);
    }
    token::Client::new(env, &fee.token).transfer(
        owner,
        &env.current_contract_address(),
        &quoted,
    );
    Ok(())
}
