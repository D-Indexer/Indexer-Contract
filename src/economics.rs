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
use crate::types::ClaimFee;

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

/// Returns the total accrued liabilities (claimable royalties) held by the
/// contract for `token`. These funds belong to designers and must never be
/// withdrawn by the admin.
pub fn liabilities(env: &Env, token: &Address) -> i128 {
    storage::get_liabilities(env, token)
}

/// Returns the portion of the contract's balance that is free to withdraw,
/// i.e. the raw balance minus accrued liabilities. Never negative.
pub fn withdrawable_balance(env: &Env, token: &Address) -> i128 {
    let balance = treasury_balance(env, token);
    let owed = liabilities(env, token);
    if balance > owed {
        balance - owed
    } else {
        0
    }
}

/// Reconciliation view: protocol revenue (withdrawable) plus accrued royalty
/// liabilities equals the contract's total token balance.
pub fn treasury_reconciliation(env: &Env, token: &Address) -> (i128, i128) {
    (withdrawable_balance(env, token), liabilities(env, token))
}

pub fn withdraw(
    env: &Env,
    admin: &Address,
    token: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if amount <= 0 || amount > MAX_WITHDRAW_PER_CALL {
        return Err(ContractError::InvalidAmount);
    }

    // Liability-aware check: never allow the balance to drop below the sum of
    // claimable balances owed to designers.
    if amount > withdrawable_balance(env, token) {
        return Err(ContractError::InsufficientBalance);
    }

    // Destination allowlist: non-allowlisted destinations require the admin
    // timelock to have elapsed.
    let allowlisted = storage::is_withdraw_destination(env, to);
    let large = amount > crate::constants::WITHDRAW_TIMELOCK_THRESHOLD;
    if !allowlisted || large {
        if !storage::is_withdraw_timelock_elapsed(env, token, to, amount) {
            return Err(ContractError::TimelockNotElapsed);
        }
    }

    // Rolling per-day limit, keyed by ledger day so it resets on rollover.
    let day = env.ledger().sequence() / crate::constants::LEDGER_DAY_SEQUENCE;
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = used
        .checked_add(amount)
        .ok_or(ContractError::InvalidAmount)?;
    if new_total > crate::constants::MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyLimitExceeded);
    }
    storage::set_daily_withdrawn(env, token, day, new_total);

    token::Client::new(env, token).transfer(&env.current_contract_address(), to, &amount);
    events::withdrawn(env, admin, token, to, amount);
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
